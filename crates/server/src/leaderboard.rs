//! Points of human players by name and day, and their best rank, for the daily, weekly and all-time tables on the landing page.
//! Kept in `leaderboard.tsv` in `$KICKBACK_DATA`, else in `$XDG_DATA_HOME/kickback` or `~/.local/share/kickback`.

use std::collections::HashMap;
use std::path::PathBuf;

use kickback_sim::{PlayerId, World};

/// Rows per table.
const TOP: usize = 50;
const SECONDS_PER_DAY: u64 = 86_400;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Tally {
    pub points: u32,
    pub kills: u32,
}

#[derive(Default)]
pub struct Leaderboard {
    /// (UTC day number, player name) to what they scored that day.
    days: HashMap<(u64, String), Tally>,
    /// The best rank each name has shown.
    ranks: HashMap<String, u16>,
    /// The score and kills each soldier had when last seen, so only new points count.
    seen: HashMap<PlayerId, (u32, u32)>,
    path: Option<PathBuf>,
    pub dirty: bool,
}

pub fn data_dir() -> Option<PathBuf> {
    let env = |k| std::env::var_os(k).map(PathBuf::from);
    env("KICKBACK_DATA").or_else(|| env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share"))).map(|d| d.join("kickback")))
}

pub fn day_of(unix_secs: u64) -> u64 {
    unix_secs / SECONDS_PER_DAY
}

impl Leaderboard {
    pub fn load(path: Option<PathBuf>) -> Leaderboard {
        let mut board = Leaderboard { path, ..Default::default() };
        let Some(text) = board.path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) else { return board };
        for line in text.lines() {
            if let Some((rank, name)) = line.strip_prefix("rank\t").and_then(|l| l.split_once('\t'))
                && let Ok(rank) = rank.parse()
            {
                board.ranks.insert(name.to_string(), rank);
                continue;
            }
            let mut f = line.splitn(4, '\t');
            let (Some(day), Some(points), Some(kills), Some(name)) = (f.next(), f.next(), f.next(), f.next()) else { continue };
            if let (Ok(day), Ok(points), Ok(kills)) = (day.parse(), points.parse(), kills.parse()) {
                board.days.insert((day, name.to_string()), Tally { points, kills });
            }
        }
        board
    }

    /// Counts what humans scored since the last call. A score that went down (a new match) starts over.
    pub fn observe(&mut self, world: &World, day: u64) {
        for s in world.soldiers.iter().filter(|s| !s.is_bot) {
            // The file keeps one row per line, fields split by tabs.
            let name = s.name.replace(['\t', '\n', '\r'], " ");
            if s.rank > self.ranks.get(&name).copied().unwrap_or(0) {
                self.ranks.insert(name.clone(), s.rank);
                self.dirty = true;
            }
            let (score, kills) = self.seen.get(&s.id).copied().unwrap_or((0, 0));
            let since = |now: u32, before: u32| if now < before { now } else { now - before };
            let (new_points, new_kills) = (since(s.score, score), since(s.kills, kills));
            self.seen.insert(s.id, (s.score, s.kills));
            if new_points + new_kills == 0 {
                continue;
            }
            let t = self.days.entry((day, name)).or_default();
            t.points += new_points;
            t.kills += new_kills;
            self.dirty = true;
        }
        self.seen.retain(|id, _| world.soldiers.iter().any(|s| s.id == *id));
    }

    pub fn save(&mut self) {
        self.dirty = false;
        let Some(path) = &self.path else { return };
        let mut text: String = self.days.iter().map(|((day, name), t)| format!("{day}\t{}\t{}\t{name}\n", t.points, t.kills)).collect();
        text.extend(self.ranks.iter().map(|(name, rank)| format!("rank\t{rank}\t{name}\n")));
        // Written beside it first, so a crash mid-write leaves the old file whole.
        let fresh = path.with_extension("tsv.new");
        if let Err(e) = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::write(&fresh, text)).and_then(|_| std::fs::rename(&fresh, path)) {
            eprintln!("leaderboard save failed: {e}");
        }
    }

    /// The best players over the last `days` days up to `today`, or of all time.
    pub fn table(&self, today: u64, days: Option<u64>) -> Vec<(String, Tally)> {
        let mut sums: HashMap<&str, Tally> = HashMap::new();
        for ((day, name), t) in &self.days {
            if days.is_none_or(|n| *day + n > today && *day <= today) {
                let sum = sums.entry(name).or_default();
                sum.points += t.points;
                sum.kills += t.kills;
            }
        }
        let mut rows: Vec<(String, Tally)> = sums.into_iter().map(|(n, t)| (n.to_string(), t)).collect();
        rows.sort_by(|a, b| b.1.points.cmp(&a.1.points).then(b.1.kills.cmp(&a.1.kills)).then(a.0.cmp(&b.0)));
        rows.truncate(TOP);
        rows
    }

    /// The best rank seen for this name, 0 if none.
    fn rank(&self, name: &str) -> u16 {
        self.ranks.get(name).copied().unwrap_or(0)
    }

    /// `{"today":[[name,points,kills,rank],...],"week":[...],"all":[...]}`.
    pub fn json(&self, today: u64) -> String {
        let rows = |days| {
            let rows: Vec<String> = self.table(today, days).iter().map(|(name, t)| format!("[{},{},{},{}]", quote(name), t.points, t.kills, self.rank(name))).collect();
            rows.join(",")
        };
        format!("{{\"today\":[{}],\"week\":[{}],\"all\":[{}]}}", rows(Some(1)), rows(Some(7)), rows(None))
    }

    /// One `table\tpoints\tkills\trank\tname` line per row, table `today`, `week` or `all`. Names hold no tabs or newlines.
    pub fn lines(&self, today: u64) -> String {
        [("today", Some(1)), ("week", Some(7)), ("all", None)]
            .into_iter()
            .flat_map(|(table, days)| self.table(today, days).into_iter().map(move |(name, t)| format!("{table}\t{}\t{}\t{}\t{name}\n", t.points, t.kills, self.rank(&name))))
            .collect()
    }
}

/// A JSON string. Player names are free text.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '<' => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_new_human_points_count_and_old_days_drop_out_of_the_week() {
        let mut world = World::new(1);
        let ann = world.add_player("Ann", false);
        world.add_player("Bot", true);
        let mut board = Leaderboard::default();
        for s in &mut world.soldiers {
            (s.score, s.kills, s.rank) = (5, 2, 7);
        }
        board.observe(&world, 10);
        board.observe(&world, 10);
        assert_eq!(board.table(10, Some(1)), vec![("Ann".to_string(), Tally { points: 5, kills: 2 })], "counted once, no bots");
        // A new match starts the score over; only what comes after counts.
        world.soldier_mut(ann).unwrap().score = 3;
        board.observe(&world, 20);
        assert_eq!(board.table(20, Some(7))[0].1.points, 3, "day 10 is out of the week");
        assert_eq!(board.table(20, None)[0].1.points, 8);
        assert!(board.json(20).starts_with("{\"today\":[[\"Ann\",3,0,7]]"));
        assert!(board.lines(20).starts_with("today\t3\t0\t7\tAnn\nweek\t3\t0\t7\tAnn\nall\t8\t2\t7\tAnn\n"));
    }

    #[test]
    fn the_file_comes_back_the_same() {
        let path = std::env::temp_dir().join(format!("kickback-board-{}.tsv", std::process::id()));
        let mut board = Leaderboard::load(Some(path.clone()));
        board.days.insert((3, "a\"b c".to_string()), Tally { points: 7, kills: 1 });
        board.ranks.insert("a\"b c".to_string(), 12);
        board.save();
        let back = Leaderboard::load(Some(path.clone()));
        let _ = std::fs::remove_file(path);
        assert_eq!(back.table(3, None), board.table(3, None));
        assert_eq!(back.rank("a\"b c"), 12);
    }
}

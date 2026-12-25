"""Builds soldier.blend: a side-view soldier rig with one action per clip.

    blender -b --factory-startup --python tools/anim/build.py

Run and walk come from the CMU motion capture library (mocap.cs.cmu.edu, free for all uses).
The other clips are keyed here. After hand edits in Blender, run only export.py, or this script
overwrites them. Units are game pixels; the soldier faces +X, Z is up, the ground is Z = 0.
"""

import math
import os

import bpy
import numpy as np
from mathutils import Matrix, Vector

HERE = os.path.dirname(os.path.abspath(__file__))
FPS = 30
THIGH = SHIN = 11.2
UPPER = FORE = 10.5
STAND_HIP = (0.0, 23.0)
# Gun points in gun space: (grip, fore, mag). Grip and fore match gun_spec in soldier_view.rs.
GUNS = {
    "rifle": ((8.2, -4.2), (18.5, -1.8), (12.4, -5.5)),
    "pistol": ((7.0, -4.2), (11.2, -5.6), (11.2, -7.5)),
    "shotgun": ((5.2, -1.8), (16.5, -1.8), (11.5, -2.2)),
    "long": ((9.2, -4.2), (19.5, -1.6), (13.5, -3.8)),
}
CONTROLS = ["hip", "head", "foot.F", "foot.B", "hand.F", "hand.B", "gun"]


def rot(v, a):
    c, s = math.cos(a), math.sin(a)
    return (v[0] * c - v[1] * s, v[0] * s + v[1] * c)


def add(a, b):
    return (a[0] + b[0], a[1] + b[1])


def shoulder_of(hip, lean):
    return add(hip, rot((-0.5, 8.0), lean))


def build_rig():
    arm_data = bpy.data.armatures.new("Soldier")
    arm = bpy.data.objects.new("Soldier", arm_data)
    bpy.context.scene.collection.objects.link(arm)
    bpy.context.view_layer.objects.active = arm
    bpy.ops.object.mode_set(mode="EDIT")
    eb = arm_data.edit_bones
    for name in CONTROLS:
        b = eb.new(name)
        b.head, b.tail = (0, 0, 0), (0, 0, 22.0 if name == "gun" else 4.0)
        b.use_deform = False
    # Display bones. IK solves knees and elbows from the controls, as the game does.
    for side, y in (("F", -1.0), ("B", 1.0)):
        thigh = eb.new("thigh." + side)
        thigh.head, thigh.tail = (0, y, 23), (0, y, 23 - THIGH)
        shin = eb.new("shin." + side)
        shin.head, shin.tail, shin.parent, shin.use_connect = thigh.tail, (0, y, 23 - THIGH - SHIN), thigh, True
        upper = eb.new("upper." + side)
        upper.head, upper.tail = (0, y, 31), (0, y, 31 - UPPER)
        fore = eb.new("fore." + side)
        fore.head, fore.tail, fore.parent, fore.use_connect = upper.tail, (0, y, 31 - UPPER - FORE), upper, True
    spine = eb.new("spine")
    spine.head, spine.tail = (0, 0, 23), (0, 0, 33.5)
    skull = eb.new("skull")
    skull.head, skull.tail = (0, 0, 33.5), (0, 0, 41)
    bpy.ops.object.mode_set(mode="POSE")
    pb = arm.pose.bones
    pb["spine"].constraints.new("COPY_TRANSFORMS").subtarget = "hip"
    for c in pb["spine"].constraints:
        c.target = arm
    pb["skull"].constraints.new("COPY_TRANSFORMS").target = arm
    pb["skull"].constraints[0].subtarget = "head"
    for side in "FB":
        for bone, anchor in (("thigh." + side, "hip"),):
            c = pb[bone].constraints.new("COPY_LOCATION")
            c.target, c.subtarget = arm, anchor
        c = pb["upper." + side].constraints.new("COPY_LOCATION")
        c.target, c.subtarget, c.head_tail = arm, "spine", 0.76
        for bone, target in (("shin." + side, "foot." + side), ("fore." + side, "hand." + side)):
            ik = pb[bone].constraints.new("IK")
            ik.target, ik.subtarget, ik.chain_count = arm, target, 2
    pb["hand.B"]["item"] = 0
    bpy.ops.object.mode_set(mode="OBJECT")
    return arm


def pose(arm, name, pos, angle):
    """Puts a control at `pos`, its axis at `angle` from +X (counter-clockwise, seen from the front)."""
    ux, uz = math.cos(angle), math.sin(angle)
    m = Matrix(((uz, ux, 0, pos[0]), (0, 0, -1, 0), (-ux, uz, 0, pos[1]), (0, 0, 0, 1)))
    pb = arm.pose.bones[name]
    pb.matrix = m
    pb.keyframe_insert("location")
    pb.keyframe_insert("rotation_quaternion")


def new_action(arm, name):
    act = bpy.data.actions.new(name)
    act.use_fake_user = True
    arm.animation_data_create()
    arm.animation_data.action = act
    return act


def key_frame(arm, frame, hip, lean, head, feet, hands, gun, item):
    """One full pose. Hands and gun are relative to the shoulder, like the game reads them."""
    bpy.context.scene.frame_set(frame)
    sh = shoulder_of(hip, lean)
    pose(arm, "hip", hip, math.pi / 2 + lean)
    pose(arm, "head", add(hip, rot((0.0, 10.5), lean)), math.pi / 2 + head)
    for side, (p, a) in zip("FB", feet):
        pose(arm, "foot." + side, p, a)
    for side, p in zip("FB", hands):
        pose(arm, "hand." + side, add(sh, p), math.pi / 2)
    pose(arm, "gun", add(sh, gun[0]), gun[1])
    pb = arm.pose.bones["hand.B"]
    pb["item"] = item
    pb.keyframe_insert('["item"]')


# Motion capture ----------------------------------------------------------------------------

def mocap_cycle(path):
    bpy.ops.import_anim.bvh(filepath=path, rotate_mode="NATIVE", axis_forward="-Z", axis_up="Y", update_scene_fps=False)
    src = [o for o in bpy.context.selected_objects if o.type == "ARMATURE"][0]
    f0, f1 = map(int, src.animation_data.action.frame_range)
    names = ["LeftUpLeg", "RightUpLeg", "LeftFoot", "RightFoot", "LeftToeBase", "RightToeBase", "LeftLeg", "RightLeg", "Neck"]
    track = {n: [] for n in names}
    # The first frame is the calibration pose. The source runs at 120 fps.
    for f in range(f0 + 1, f1 + 1, 120 // FPS):
        bpy.context.scene.frame_set(f)
        for n in names:
            track[n].append(list(src.matrix_world @ src.pose.bones[n].head))
    bpy.data.objects.remove(src)
    t = {n: np.array(v) for n, v in track.items()}
    hip = (t["LeftUpLeg"] + t["RightUpLeg"]) / 2
    move = hip[-1, :2] - hip[0, :2]
    fwd = move / np.linalg.norm(move)
    leg = np.mean(np.linalg.norm(t["RightUpLeg"] - t["RightLeg"], axis=1) + np.linalg.norm(t["RightLeg"] - t["RightFoot"], axis=1))
    s = (THIGH + SHIN) / leg
    ground = min(t["LeftToeBase"][:, 2].min(), t["RightToeBase"][:, 2].min())

    def flat(p):
        return np.stack([((p[:, :2] - hip[:, :2]) @ fwd) * s, (p[:, 2] - ground) * s], 1)

    h, neck = flat(hip), flat(t["Neck"])
    # One gait cycle: from one forward-most reach of the near foot to the next, taken from the middle.
    ax = flat(t["RightFoot"])[:, 0]
    peaks = [i for i in range(1, len(ax) - 1) if ax[i] >= ax[i - 1] and ax[i] > ax[i + 1]]
    mid = len(peaks) // 2 - 1
    a, b = peaks[mid], peaks[mid + 1]
    speed = np.linalg.norm(hip[b, :2] - hip[a, :2]) * s
    frames = []
    for i in range(a, b + 1):
        def foot(side):
            ankle, toe = flat(t[side + "Foot"])[i], flat(t[side + "ToeBase"])[i]
            return (float(ankle[0]), float(ankle[1])), float(math.atan2(toe[1] - ankle[1], toe[0] - ankle[0]))
        lean = -math.atan2(neck[i, 0] - h[i, 0], neck[i, 1] - h[i, 1])
        frames.append(((float(h[i, 0]), float(h[i, 1])), lean, foot("Right"), foot("Left")))
    # A flat foot reads as 0 in the game. The toes sit lower than the ankle in the source, so the
    # angle of a foot flat on the ground (ankle at its lowest) is taken as zero.
    feet = [f[2] for f in frames] + [f[3] for f in frames]
    low = min(p[1] for p, _ in feet)
    rest = np.mean([a for p, a in feet if p[1] < low + 1.0])
    return [(hip, lean, (fa, aa - rest), (fb, ab - rest)) for hip, lean, (fa, aa), (fb, ab) in frames], speed


def mocap_action(arm, name, bvh):
    frames, stride = mocap_cycle(os.path.join(HERE, "mocap", bvh))
    act = new_action(arm, name)
    act["stride"] = stride
    act["loop"] = 1
    for i, (hip, lean, ff, fb) in enumerate(frames):
        key_frame(arm, i, hip, lean, 0.0, (ff, fb), ((16.5, -3.0), (16.0, -1.0)), ((2.0, -1.0), 0.0), 0)


# Keyed clips -------------------------------------------------------------------------------

def keyed_action(arm, name, keys, loop=False, stride=0.0, seconds=1.0):
    """`keys` are (time 0..1, pose dict). Missing entries keep the value of the key before."""
    act = new_action(arm, name)
    act["loop"] = int(loop)
    act["stride"] = stride
    act["seconds"] = seconds
    last = dict(hip=STAND_HIP, lean=0.0, head=0.0, feet=(((3.5, 1.5), 0.0), ((-3.0, 1.5), 0.0)), hands=((16.5, -3.0), (16.0, -1.0)), gun=((2.0, -1.0), 0.0), item=0)
    n = max(1, round(seconds * FPS))
    for t, k in keys:
        last = {**last, **k}
        g_pos, g_ang = last["gun"]
        sh = (0.0, 0.0)
        hands = tuple(on_gun(h, g_pos, g_ang, last.get("kind", "rifle")) if isinstance(h, tuple) and isinstance(h[0], str) else h for h in last["hands"])
        key_frame(arm, round(t * n), last["hip"], last["lean"], last["head"], last["feet"], hands, last["gun"], last["item"])
    return act


def on_gun(h, g_pos, g_ang, kind):
    """("mag", dx, dy) is a point on the gun, offset in gun space, as a hand target near the shoulder."""
    name, dx, dy = h
    grip, fore, mag = GUNS[kind]
    base = {"grip": grip, "fore": fore, "mag": mag, "handle": (grip[0] + 1.0, 1.5), "muzzle": (fore[0] + 9.0, 0.0)}[name]
    return add(g_pos, rot((base[0] + dx, base[1] + dy), g_ang))


HOLD = ((2.0, -1.0), 0.0)
LOW = ((1.0, -2.5), -0.45)


def crawl():
    """Army crawl. Elbows reach forward in turn and pull; the leg on the other side draws up and pushes."""
    keys = []
    for i in range(9):
        u = i / 8
        w = math.sin(u * 2 * math.pi)
        reach_f, reach_b = max(w, 0.0), max(-w, 0.0)
        hip = (-1.5 * math.cos(u * 4 * math.pi), 5.0 + 0.6 * abs(w))
        feet = (
            ((-25.0 + 12.0 * reach_b, 2.5 + 3.5 * reach_b), -1.3 + 0.7 * reach_b),
            ((-25.0 + 12.0 * reach_f, 4.0 + 3.5 * reach_f), -1.3 + 0.7 * reach_f),
        )
        # The forearms lie on the ground in front of the face; the reaching one lifts and goes further.
        hands = ((15.0 + 9.0 * reach_f, -4.5 + 2.5 * reach_f), (13.0 + 9.0 * reach_b, -3.5 + 2.5 * reach_b))
        gun = ((9.0 + 5.0 * reach_f, -2.5 + 1.0 * reach_f), 0.06 + 0.05 * w)
        keys.append((u, dict(hip=hip, lean=-math.pi / 2 + 0.12 + 0.03 * w, head=-1.0 + 0.05 * w, feet=feet, hands=hands, gun=gun)))
    return keys


def bomb_work():
    """Kneeling at the bomb, hands busy on it. The game eases into it, then loops it."""
    hip = (-3.0, 12.0)
    feet = (((7.0, 1.5), 0.0), ((-14.0, 2.0), -1.25))
    gun = ((-6.0, -2.0), -2.1)
    keys = []
    for i in range(7):
        u = i / 6
        a, b = math.sin(u * 2 * math.pi), math.sin(u * 4 * math.pi + 1.0)
        hands = ((13.0 + 1.5 * a, -12.0 + 2.0 * max(b, 0.0)), (11.0 - 1.0 * a, -13.0 + 1.5 * max(-b, 0.0)))
        keys.append((u, dict(hip=hip, lean=-0.55 + 0.03 * a, head=-0.5 + 0.06 * b, feet=feet, hands=hands, gun=gun)))
    return keys


def throw():
    """Grenade throw. 0..0.3 draws the hand back behind the head (held while charging), then the whip and follow-through."""
    grip = ("grip", 0, 0)
    stand = (((3.5, 1.5), 0.0), ((-3.0, 1.5), 0.0))
    step = (((8.0, 1.5), 0.05), ((-7.5, 1.5), -0.25))
    low = ((3.0, -5.0), -0.75)
    return [
        (0.0, dict(gun=HOLD, hands=(grip, ("fore", 0, 0)), feet=stand)),
        (0.12, dict(gun=low, hands=(grip, (-2.0, 6.0)), lean=0.1, hip=(-0.5, 22.5))),
        (0.3, dict(hands=(grip, (-9.5, 9.5)), lean=0.28, head=0.25, hip=(-2.0, 22.0), feet=step)),
        (0.42, dict(hands=(grip, (-1.0, 14.0)), lean=0.08, head=0.1, hip=(0.0, 22.0))),
        (0.52, dict(hands=(grip, (14.0, 8.0)), lean=-0.32, head=-0.1, hip=(3.0, 21.0), feet=(((8.0, 1.5), 0.05), ((-7.0, 3.5), -0.8)))),
        (0.7, dict(hands=(grip, (12.0, -4.0)), lean=-0.28, head=-0.05, hip=(3.0, 21.5))),
        (1.0, dict(gun=HOLD, hands=(grip, ("fore", 0, 0)), lean=0.0, head=0.0, hip=STAND_HIP, feet=stand)),
    ]


def air():
    """Feet off the ground, by vertical speed: 0 rising fast, 0.5 at the top, 1 falling fast."""
    return [
        (0.0, dict(hip=STAND_HIP, lean=-0.06, head=0.1, feet=(((6.0, 10.5), -0.35), ((-5.0, 3.5), -0.75)))),
        (0.5, dict(lean=0.0, head=0.0, feet=(((4.5, 9.0), -0.25), ((-1.5, 7.5), -0.45)))),
        (1.0, dict(lean=0.1, head=0.15, feet=(((3.5, 2.0), -0.05), ((-4.5, 4.0), -0.55)))),
    ]


def land():
    """Landing from a fall: knees take the weight, the chest dips forward, then back up."""
    return [
        (0.0, dict(hip=(0.0, 21.5), lean=-0.05, feet=(((5.0, 1.5), 0.0), ((-4.5, 1.5), -0.1)))),
        (0.22, dict(hip=(-1.0, 13.5), lean=-0.4, head=0.25, feet=(((6.5, 1.5), 0.0), ((-6.5, 1.5), -0.3)))),
        (0.55, dict(hip=(-0.5, 19.0), lean=-0.15, head=0.1)),
        (1.0, dict(hip=STAND_HIP, lean=0.0, head=0.0, feet=(((3.5, 1.5), 0.0), ((-3.0, 1.5), 0.0)))),
    ]


STAND = (((3.5, 1.5), 0.0), ((-3.0, 1.5), 0.0))
HELD, REST = ("grip", 0, 0), ("fore", 0, 0)
# Where a long gun hangs on the back and a pistol sits in the holster, from the shoulder. SLUNG and HOLSTER in soldier_view.rs match.
SLUNG = ((-6.5, -13.0), 1.72)
HOLSTER = ((-3.5, -9.0), -1.75)


def vault():
    """Over a low wall: the off hand takes the weight, the hips pass low and sideways, both legs swing through in front."""
    tucked = ((0.0, -4.0), 0.55)
    return [
        (0.0, dict(hip=(1.0, 19.5), lean=-0.34, head=-0.05, gun=((1.0, -3.0), 0.2), hands=(HELD, (9.0, -10.0)), feet=(((5.0, 3.0), -0.1), ((-9.0, 2.5), -0.6)))),
        (0.16, dict(hip=(0.0, 17.0), lean=-0.62, head=0.05, gun=tucked, feet=(((9.0, 8.0), 0.25), ((-11.0, 1.0), -1.0)))),
        (0.34, dict(hip=(-1.0, 14.0), lean=-0.55, head=0.15, feet=(((12.0, 9.5), 0.35), ((-7.0, 7.5), -1.1)))),
        (0.5, dict(hip=(0.5, 13.0), lean=-0.22, head=0.05, gun=((0.5, -3.0), 0.75), hands=(HELD, (-8.0, -15.0)), feet=(((15.0, 6.0), 0.3), ((7.0, 8.5), -0.2)))),
        (0.66, dict(hip=(0.5, 16.0), lean=0.06, head=-0.05, gun=((1.0, -2.0), 0.6), hands=(HELD, (-13.0, -5.0)), feet=(((13.0, 0.5), 0.1), ((9.0, 5.0), -0.1)))),
        (0.82, dict(hip=(1.0, 18.0), lean=-0.12, head=-0.1, gun=((1.5, -2.5), 0.1), hands=(HELD, (0.0, -9.0)), feet=(((8.0, 1.0), 0.0), ((0.5, 2.5), -0.35)))),
        (0.92, dict(hip=(0.5, 14.5), lean=-0.48, head=0.15, hands=(HELD, REST), feet=(((7.0, 1.5), 0.0), ((-6.0, 1.5), -0.35)))),
        (1.0, dict(hip=(1.0, 17.0), lean=-0.4, head=0.1, gun=HOLD, feet=(((8.0, 1.5), 0.0), ((-7.0, 2.0), -0.5)))),
    ]


def mount():
    """Up onto something waist high: a hand on top, a knee over it, then a push off that leg."""
    return [
        (0.0, dict(hip=(1.0, 19.5), lean=-0.3, head=0.0, gun=((1.0, -3.0), 0.2), hands=(HELD, (9.0, -8.0)), feet=(((5.0, 2.0), 0.0), ((-8.0, 2.0), -0.5)))),
        (0.25, dict(hip=(0.0, 18.0), lean=-0.55, head=0.15, gun=((0.0, -4.0), 0.5), feet=(((9.0, 13.0), 0.2), ((-7.0, 0.5), -0.8)))),
        (0.5, dict(hip=(1.0, 15.0), lean=-0.85, head=0.35, feet=(((8.0, 6.0), 0.1), ((-11.0, -3.0), -1.2)))),
        (0.75, dict(hip=(2.0, 14.0), lean=-0.7, head=0.3, hands=(HELD, (6.0, -9.0)), feet=(((7.0, 1.5), 0.0), ((-9.0, 5.0), -1.1)))),
        (1.0, dict(hip=(1.0, 19.5), lean=-0.25, head=0.05, gun=HOLD, hands=(HELD, REST), feet=(((6.0, 1.5), 0.0), ((-5.0, 2.0), -0.3)))),
    ]


def pull_up():
    """Hands on a high edge. The body drops into the arms and swings, the boots scrape for grip, the chest comes over, a knee follows."""
    up = ((5.0, 19.0), (6.0, 18.0))
    return [
        (0.0, dict(hip=(0.0, 18.0), lean=-0.1, head=0.45, gun=SLUNG, hands=((8.0, 12.0), (9.0, 11.0)), feet=(((3.0, 1.5), 0.0), ((-5.0, 1.5), -0.2)))),
        (0.14, dict(hip=(1.0, 24.0), lean=0.06, head=0.6, hands=up, feet=(((0.0, -1.0), -0.8), ((-5.0, 0.0), -1.0)))),
        (0.26, dict(hip=(-3.0, 23.0), lean=0.2, head=0.5, feet=(((4.0, 2.0), -0.6), ((-1.0, -0.5), -0.9)))),
        (0.36, dict(hip=(-1.0, 22.5), lean=0.02, head=0.45, feet=(((5.0, 8.0), 0.5), ((-6.0, 0.0), -1.0)))),
        (0.5, dict(hip=(-2.0, 21.5), lean=-0.08, head=0.4, feet=(((5.5, 1.0), 0.3), ((4.5, 10.0), 0.6)))),
        (0.62, dict(hip=(-2.5, 20.0), lean=-0.3, head=0.35, hands=((8.0, 2.0), (9.0, 1.0)), feet=(((5.0, 9.0), 0.5), ((3.0, 1.5), -0.3)))),
        (0.76, dict(hip=(-1.0, 19.0), lean=-0.75, head=0.4, hands=((8.0, -12.0), (9.0, -13.0)), feet=(((3.0, 15.0), 0.1), ((-4.0, -2.0), -1.0)))),
        (0.88, dict(hip=(0.0, 14.0), lean=-0.95, head=0.5, hands=((9.0, -13.0), (7.0, -14.0)), feet=(((7.0, 4.0), 0.0), ((-11.0, 1.0), -1.3)))),
        (1.0, dict(hip=(0.0, 14.5), lean=-0.6, head=0.25, hands=((6.0, -10.0), (6.0, -11.0)), feet=(((8.0, 1.5), 0.0), ((-9.0, 3.5), -0.8)))),
    ]


def ladder():
    """Two rungs per loop. A hand and the other foot hold while the other two reach; a held rung sinks as fast as the body climbs."""
    keys = []
    for i in range(17):
        u = i / 16

        def hold(o):
            """Height against the middle of the stroke, and how far the limb is off its rung."""
            v = (u + o) % 1.0
            if v < 0.5:
                return 7.0 - 28.0 * v, 0.0
            w = (v - 0.5) * 2.0
            return -7.0 + 14.0 * w * w * (3.0 - 2.0 * w), math.sin(w * math.pi)

        (hf, of), (hb, ob) = hold(0.0), hold(0.5)
        side = math.sin(u * 2 * math.pi)
        hip = (-4.5 + 0.8 * abs(side), 22.0 + 0.8 * math.sin(u * 4 * math.pi))
        lean = 0.06 + 0.05 * side
        sh = shoulder_of(hip, lean)
        hand = lambda h, o: (6.5 - 3.5 * o - sh[0], 34.5 + h - sh[1])
        foot = lambda h, o: ((4.0 - 5.0 * o, 8.0 + h), 0.12 - 0.7 * o)
        keys.append((u, dict(hip=hip, lean=lean, head=0.28 - 0.06 * side, gun=SLUNG, hands=(hand(hf, of), hand(hb, ob)), feet=(foot(hb, ob), foot(hf, of)))))
    return keys


def ladder_top():
    """Off the last rungs: hands on the edge, a leg over it, then the weight follows."""
    return [
        (0.0, dict(hip=(-4.0, 22.0), lean=0.04, head=0.35, gun=SLUNG, hands=((10.0, 14.0), (10.0, 12.0)), feet=(((4.0, 12.0), 0.1), ((3.0, 2.0), 0.1)))),
        (0.3, dict(hip=(-3.5, 21.0), lean=-0.2, head=0.35, hands=((10.0, 1.0), (10.0, -1.0)), feet=(((4.0, 5.0), 0.1), ((3.5, 11.0), 0.1)))),
        (0.5, dict(hip=(-2.0, 18.0), lean=-0.55, head=0.35, hands=((9.0, -10.0), (9.0, -11.0)), feet=(((9.0, 13.0), 0.3), ((-3.0, 1.0), -0.6)))),
        (0.7, dict(hip=(0.0, 14.5), lean=-0.7, head=0.35, hands=((4.0, -14.0), (2.0, -14.0)), feet=(((11.0, 5.0), 0.1), ((-9.0, 5.0), -0.9)))),
        (0.86, dict(hip=(1.0, 16.0), lean=-0.45, head=0.2, hands=((4.0, -10.0), (5.0, -10.0)), feet=(((8.0, 1.5), 0.0), ((-3.0, 7.0), -0.6)))),
        (1.0, dict(hip=(0.5, 18.5), lean=-0.25, head=0.1, feet=(((6.0, 1.5), 0.0), ((-5.0, 1.5), -0.1)))),
    ]


def slide():
    """Feet first on the thigh of the folded leg, chest back, then the momentum lifts the body into a crouch."""
    return [
        (0.0, dict(hip=(1.0, 18.0), lean=-0.15, head=0.0, feet=(((9.0, 5.0), 0.3), ((-8.0, 2.0), -0.5)))),
        (0.14, dict(hip=(-3.0, 8.5), lean=0.42, head=-0.15, feet=(((17.0, 3.0), 0.5), ((3.0, 3.0), -1.0)))),
        (0.4, dict(hip=(-4.0, 6.5), lean=0.58, head=-0.25, feet=(((17.5, 2.0), 0.6), ((2.0, 2.0), -1.25)))),
        (0.72, dict(hip=(-3.5, 7.0), lean=0.4, head=-0.15, feet=(((16.0, 2.0), 0.45), ((1.0, 2.0), -1.2)))),
        (0.88, dict(hip=(-1.0, 10.0), lean=-0.15, head=0.0, feet=(((11.0, 1.5), 0.1), ((-6.0, 2.5), -1.0)))),
        (1.0, dict(hip=(-1.0, 12.5), lean=-0.5, head=0.0, feet=(((7.5, 1.5), 0.0), ((-13.0, 4.5), -0.75)))),
    ]


PRONE = dict(hip=(-3.0, 6.0), lean=-1.45, head=-1.1, feet=(((-25.0, 2.5), -1.3), ((-25.0, 4.0), -1.3)))


def prone_down():
    """A knee, a hand, then the chest. The gun stays up out of the dirt."""
    carry = ((3.0, -3.0), 0.35)
    return [
        (0.0, dict(hip=(0.0, 21.0), lean=-0.15, head=0.0, gun=HOLD, hands=(HELD, REST), feet=(((5.0, 1.5), 0.0), ((-5.0, 1.5), -0.2)))),
        (0.3, dict(hip=(-1.0, 12.5), lean=-0.62, head=0.2, gun=carry, hands=(HELD, (11.0, -12.0)), feet=(((8.0, 1.5), 0.0), ((-14.0, 2.0), -1.1)))),
        (0.52, dict(hip=(-2.0, 10.5), lean=-1.0, head=0.0, gun=((5.0, -2.0), 0.4), hands=(HELD, (8.0, -13.5)), feet=(((-4.0, 2.5), -0.6), ((-19.0, 2.5), -1.25)))),
        (0.74, dict(hip=(-3.0, 7.5), lean=-1.3, head=-0.6, gun=((6.0, -2.0), 0.25), hands=(HELD, (10.0, -8.0)), feet=(((-18.0, 3.0), -1.1), ((-24.0, 4.0), -1.3)))),
        (0.88, dict(PRONE, hip=(-3.0, 5.0), head=-0.9, hands=(HELD, REST), gun=((3.0, -2.5), 0.1))),
        (1.0, dict(PRONE, gun=HOLD)),
    ]


def prone_up():
    """A push off the hand, a foot under the body, then the thigh lifts all of it."""
    carry = ((4.0, -3.0), 0.3)
    return [
        (0.0, dict(PRONE, gun=HOLD, hands=(HELD, REST))),
        (0.22, dict(hip=(-4.0, 9.0), lean=-1.12, head=-0.4, gun=carry, hands=(HELD, (7.0, -13.0)), feet=(((-15.0, 3.0), -0.9), ((-24.0, 3.0), -1.3)))),
        (0.46, dict(hip=(-3.0, 12.5), lean=-0.85, head=0.1, hands=(HELD, (9.0, -14.0)), feet=(((5.0, 2.0), 0.05), ((-17.0, 2.5), -1.2)))),
        (0.66, dict(hip=(-0.5, 15.0), lean=-0.7, head=0.25, gun=((2.0, -4.0), 0.1), hands=(HELD, (9.0, -8.0)), feet=(((6.0, 1.5), 0.0), ((-12.0, 2.0), -0.9)))),
        (0.85, dict(hip=(0.5, 20.5), lean=-0.3, head=0.1, hands=(HELD, REST), feet=(((5.0, 1.5), 0.0), ((-5.0, 2.0), -0.4)))),
        (1.0, dict(hip=STAND_HIP, lean=0.0, head=0.0, gun=HOLD, feet=STAND)),
    ]


def butt():
    """The blow lands at 0.42. The butt drops back past the hip, then comes up through the target with the whole body behind it."""
    return [
        (0.0, dict(gun=HOLD, hands=(HELD, REST), feet=STAND)),
        (0.16, dict(hip=(-3.0, 21.0), lean=0.16, head=-0.1, gun=((-4.0, -5.0), 0.8), feet=(((4.0, 1.5), 0.0), ((-8.0, 1.5), -0.1)))),
        (0.3, dict(hip=(-4.0, 19.5), lean=0.22, head=-0.15, gun=((-7.0, -8.0), 1.15), feet=(((6.0, 4.5), 0.2), ((-9.0, 1.5), -0.1)))),
        (0.37, dict(hip=(1.0, 19.5), lean=-0.1, head=-0.05, gun=((5.0, -8.0), 1.75), feet=(((13.0, 3.0), 0.2), ((-9.0, 2.0), -0.4)))),
        (0.42, dict(hip=(6.0, 18.5), lean=-0.42, head=0.1, gun=((17.0, 0.0), 2.5), feet=(((14.0, 1.5), 0.0), ((-8.5, 3.0), -0.7)))),
        (0.5, dict(hip=(7.0, 18.0), lean=-0.55, head=0.15, gun=((17.5, 5.0), 2.85), feet=(((14.0, 1.5), 0.0), ((-8.0, 3.5), -0.8)))),
        (0.62, dict(hip=(6.0, 18.5), lean=-0.45, head=0.1, gun=((13.0, 2.0), 2.4))),
        (0.8, dict(hip=(2.0, 20.5), lean=-0.15, head=0.0, gun=((3.0, -4.0), 0.9), feet=(((8.0, 1.5), 0.0), ((-5.0, 1.5), -0.2)))),
        (1.0, dict(hip=STAND_HIP, lean=0.0, head=0.0, gun=HOLD, feet=STAND)),
    ]


def knife():
    """The off hand pulls the knife from the vest and drives it in at 0.38. The pistol stays close to the chest."""
    close = ((-4.0, -4.0), 0.45)
    return [
        (0.0, dict(kind="pistol", gun=HOLD, hands=(HELD, REST), feet=STAND, item=0)),
        (0.1, dict(gun=close, hands=(HELD, (2.0, -5.0)), lean=0.05)),
        (0.13, dict(item=4)),
        (0.27, dict(hip=(-3.0, 20.5), lean=0.2, head=-0.1, hands=(HELD, (-11.0, -4.0)), feet=(((6.0, 3.5), 0.2), ((-8.0, 1.5), -0.1)))),
        (0.38, dict(hip=(5.0, 18.5), lean=-0.42, head=0.1, hands=(HELD, (20.0, -1.0)), feet=(((13.0, 1.5), 0.0), ((-8.0, 3.0), -0.7)))),
        (0.48, dict(hip=(6.0, 18.0), lean=-0.5, head=0.12, hands=(HELD, (19.5, 1.5)))),
        (0.66, dict(hip=(3.0, 20.0), lean=-0.2, head=0.0, hands=(HELD, (6.0, -6.0)), feet=(((8.0, 1.5), 0.0), ((-5.0, 1.5), -0.2)))),
        (0.8, dict(hands=(HELD, (2.0, -5.0)), item=0)),
        (1.0, dict(hip=STAND_HIP, lean=0.0, head=0.0, gun=HOLD, hands=(HELD, REST), feet=STAND)),
    ]


def stagger():
    """Knocked off balance: head and chest go back, the gun flies up, two steps to catch the weight."""
    return [
        (0.0, dict(gun=HOLD, hands=(HELD, REST), feet=STAND)),
        (0.12, dict(hip=(-3.0, 21.0), lean=0.5, head=0.55, gun=((-1.0, 1.0), 1.0), hands=(HELD, (6.0, 9.0)), feet=(((5.0, 3.5), 0.3), ((-6.0, 1.5), 0.0)))),
        (0.32, dict(hip=(-4.0, 18.0), lean=0.42, head=0.25, gun=((-1.0, -2.0), 0.7), hands=(HELD, (12.0, 3.0)), feet=(((3.0, 1.5), 0.0), ((-12.0, 1.5), -0.2)))),
        (0.56, dict(hip=(-3.0, 17.0), lean=-0.25, head=-0.35, gun=((0.0, -5.0), -0.5), hands=(HELD, (7.0, -8.0)))),
        (0.8, dict(hip=(-1.0, 20.0), lean=-0.2, head=-0.1, gun=LOW, hands=(HELD, REST), feet=(((4.0, 1.5), 0.0), ((-7.0, 1.5), -0.1)))),
        (1.0, dict(hip=STAND_HIP, lean=0.0, head=0.0, gun=HOLD, feet=STAND)),
    ]


def draw_long():
    """A long gun off the back: it comes up past the ear, tips over the shoulder and drops into both hands."""
    return [
        (0.0, dict(gun=SLUNG, hands=(HELD, (8.0, -9.0)))),
        (0.2, dict(gun=((-7.5, -7.0), 1.68), lean=-0.1)),
        (0.45, dict(gun=((-3.0, -2.0), 1.35), lean=0.08, hands=(HELD, (11.0, 2.0)))),
        (0.68, dict(gun=((1.0, -1.0), 0.6), lean=0.05, hands=(HELD, REST))),
        (0.84, dict(gun=((2.5, -4.0), -0.12), lean=-0.06)),
        (1.0, dict(gun=HOLD, lean=0.0)),
    ]


def draw_side():
    """A pistol out of the holster: up along the ribs, then out into both hands."""
    return [
        (0.0, dict(kind="pistol", gun=HOLSTER, hands=(HELD, (7.0, -7.0)))),
        (0.3, dict(gun=((-5.0, -3.0), -1.35), lean=0.04)),
        (0.55, dict(gun=((-2.0, -4.0), -0.5), hands=(HELD, (6.0, -6.0)))),
        (0.8, dict(gun=((2.5, -1.5), 0.1), lean=-0.05, hands=(HELD, REST))),
        (1.0, dict(gun=HOLD, lean=0.0)),
    ]


def carry():
    """The gun across the body on the run. It drops with every step and swings from side to side."""
    keys = []
    for i in range(9):
        u = i / 8
        side, step = math.sin(u * 2 * math.pi), math.cos(u * 4 * math.pi + 0.6)
        keys.append((u, dict(gun=((-2.5 + 1.6 * side, -7.0 + 1.1 * step), 0.42 + 0.1 * side - 0.05 * step), hands=(HELD, REST), lean=-0.05 + 0.03 * side)))
    return keys


def main():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.fps = FPS
    arm = build_rig()
    mocap_action(arm, "run", "09_01.bvh")
    mocap_action(arm, "walk", "02_01.bvh")
    keyed_action(arm, "crawl", crawl(), loop=True, stride=30.0)
    keyed_action(arm, "bomb_work", bomb_work(), loop=True, seconds=1.2)
    keyed_action(arm, "throw", throw(), seconds=1.0)
    keyed_action(arm, "air", air(), seconds=0.5)
    keyed_action(arm, "land", land(), seconds=0.5)
    keyed_action(arm, "vault", vault(), seconds=0.68)
    keyed_action(arm, "mount", mount(), seconds=0.6)
    keyed_action(arm, "pull_up", pull_up(), seconds=1.15)
    keyed_action(arm, "ladder", ladder(), loop=True, stride=28.0, seconds=1.0)
    keyed_action(arm, "ladder_top", ladder_top(), seconds=0.9)
    keyed_action(arm, "slide", slide(), seconds=0.75)
    keyed_action(arm, "prone_down", prone_down(), seconds=0.6)
    keyed_action(arm, "prone_up", prone_up(), seconds=0.6)
    keyed_action(arm, "butt", butt(), seconds=1.0)
    keyed_action(arm, "knife", knife(), seconds=0.72)
    keyed_action(arm, "stagger", stagger(), seconds=0.85)
    keyed_action(arm, "draw_long", draw_long(), seconds=0.6)
    keyed_action(arm, "draw_side", draw_side(), seconds=0.4)
    keyed_action(arm, "carry", carry(), loop=True, seconds=0.6)
    arm.animation_data.action = bpy.data.actions["run"]
    bpy.ops.wm.save_as_mainfile(filepath=os.path.join(HERE, "soldier.blend"))


main()

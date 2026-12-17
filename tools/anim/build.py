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


POUCH = (-3.0, -15.0)
HOLD = ((2.0, -1.0), 0.0)
LOW = ((1.0, -2.5), -0.45)


def reload_mag(kind, beats):
    """Magazine swap; `beats` are the times of release, out, in, slap and charge (see reload_beats in audio.rs)."""
    rel, out, mag_in, slap, charge = beats
    k = dict(kind=kind)
    keys = [
        (0.0, dict(k, gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)),
        (rel - 0.02, dict(gun=LOW, hands=(("grip", 0, 0), ("mag", 0, -1)))),
        (out, dict(gun=((1.0, -2.5), -0.5), hands=(("grip", 0, 0), ("mag", 0, -9)), item=1)),
        (out + 0.08, dict(hands=(("grip", 0, 0), (2.0, -16.0)), item=0)),
        (out + 0.2, dict(hands=(("grip", 0, 0), POUCH), item=1)),
        (mag_in - 0.08, dict(gun=((1.0, -2.0), -0.4), hands=(("grip", 0, 0), ("mag", 0, -8)))),
        (mag_in, dict(hands=(("grip", 0, 0), ("mag", 0, -1)), item=0)),
    ]
    if slap:
        keys += [(slap - 0.04, dict(hands=(("grip", 0, 0), ("mag", 0, -6)))), (slap, dict(gun=((1.0, -2.2), -0.33), hands=(("grip", 0, 0), ("mag", 0, -1.5))))]
    keys += [
        (charge - 0.07, dict(gun=((1.5, -1.5), -0.1), hands=(("grip", 0, 0), ("handle", 0, 0)))),
        (charge, dict(hands=(("grip", 0, 0), ("handle", -6, 0)))),
        (charge + 0.06, dict(gun=((1.8, -1.2), -0.04), hands=(("grip", 0, 0), ("handle", -3, 5)))),
        (1.0, dict(gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)))),
    ]
    return keys


def reload_bolt():
    k = dict(kind="long")
    up = ("handle", 1, 1)
    return [
        (0.0, dict(k, gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)),
        (0.05, dict(gun=((1.5, -1.5), -0.15), hands=(("grip", 0, 0), up))),
        (0.08, dict(hands=(("grip", 0, 0), ("handle", 1, 4)))),
        (0.15, dict(hands=(("grip", 0, 0), ("handle", -6, 4)))),
        (0.2, dict(gun=LOW, hands=(("grip", 0, 0), ("mag", 0, -1)))),
        (0.27, dict(hands=(("grip", 0, 0), ("mag", 0, -8)), item=1)),
        (0.35, dict(hands=(("grip", 0, 0), (2.0, -16.0)), item=0)),
        (0.48, dict(hands=(("grip", 0, 0), POUCH), item=1)),
        (0.58, dict(hands=(("grip", 0, 0), ("mag", 0, -7)))),
        (0.64, dict(hands=(("grip", 0, 0), ("mag", 0, -1)), item=0)),
        (0.72, dict(gun=((1.5, -1.5), -0.12), hands=(("grip", 0, 0), ("handle", -6, 4)))),
        (0.8, dict(hands=(("grip", 0, 0), ("handle", 1, 4)))),
        (0.88, dict(hands=(("grip", 0, 0), up))),
        (1.0, dict(gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)))),
    ]


def reload_shells(count):
    """Tube magazine: a shell from the belt into the port under the gun, again and again, then a pump."""
    k = dict(kind="shotgun")
    tilt = ((1.0, -2.0), -0.3)
    keys = [(0.0, dict(k, gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)), (0.04, dict(gun=tilt))]
    for i in range(count):
        t = 0.06 + i * 0.68 / count
        step = 0.68 / count
        keys += [(t, dict(hands=(("grip", 0, 0), POUCH), item=2)), (t + step * 0.45, dict(hands=(("grip", 0, 0), ("mag", -1, -3)))), (t + step * 0.55, dict(hands=(("grip", 0, 0), ("mag", 1, -1)), item=0))]
    keys += [
        (0.78, dict(gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)))),
        (0.82, dict(gun=((1.0, -0.8), 0.04), hands=(("grip", 0, 0), ("fore", -6, 0)))),
        (0.9, dict(gun=((2.0, -1.0), 0.02), hands=(("grip", 0, 0), ("fore", 0, 0)))),
        (1.0, dict(gun=HOLD)),
    ]
    return keys


def reload_break(kind, shells, item):
    """Break action: the barrel drops, spent shells fall out, new rounds go in, a flick shuts it."""
    k = dict(kind=kind)
    open_ = ((1.0, -2.0), -0.75)
    keys = [
        (0.0, dict(k, gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)),
        (0.08, dict(gun=open_, hands=(("grip", 0, 0), ("fore", 0, 0)))),
        (0.18, dict(gun=((1.0, -1.0), -0.95))),
        (0.3, dict(hands=(("grip", 0, 0), POUCH), item=item)),
    ]
    for i, t in enumerate(shells):
        keys += [(t - 0.06, dict(hands=(("grip", 0, 0), ("grip", 4, 3)), item=item)), (t, dict(hands=(("grip", 0, 0), ("grip", 6, 1)), item=0))]
        if i + 1 < len(shells):
            keys.append((t + 0.04, dict(hands=(("grip", 0, 0), POUCH), item=item)))
    keys += [
        (0.76, dict(gun=open_, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)),
        (0.82, dict(gun=((2.0, -0.8), 0.08))),
        (1.0, dict(gun=HOLD)),
    ]
    return keys


def reload_cylinder():
    k = dict(kind="pistol")
    return [
        (0.0, dict(k, gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)),
        (0.08, dict(gun=((1.0, -2.0), -0.3), hands=(("grip", 0, 0), ("mag", -1, 0)))),
        (0.14, dict(gun=((0.0, 1.0), 1.1), hands=(("grip", 0, 0), ("mag", 0, 2)))),
        (0.22, dict(gun=((0.0, 1.5), 1.25), hands=(("grip", 0, 0), ("muzzle", -6, 0)))),
        (0.4, dict(gun=((0.5, -2.0), -0.9), hands=(("grip", 0, 0), POUCH), item=1)),
        (0.56, dict(hands=(("grip", 0, 0), ("mag", 0, -5)))),
        (0.62, dict(hands=(("grip", 0, 0), ("mag", 0, -1)), item=0)),
        (0.78, dict(gun=((1.0, -2.0), -0.4), hands=(("grip", 0, 0), ("mag", -1, 1)))),
        (0.84, dict(gun=((2.0, -1.0), 0.1))),
        (1.0, dict(gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)))),
    ]


def reload_belt():
    k = dict(kind="rifle")
    lid = ("handle", 3, 2)
    return [
        (0.0, dict(k, gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)),
        (0.08, dict(gun=((1.5, -1.5), -0.12), hands=(("grip", 0, 0), lid))),
        (0.12, dict(hands=(("grip", 0, 0), ("handle", 2, 8)))),
        (0.18, dict(gun=LOW, hands=(("grip", 0, 0), ("mag", 0, -1)))),
        (0.24, dict(hands=(("grip", 0, 0), ("mag", 0, -9)), item=1)),
        (0.32, dict(hands=(("grip", 0, 0), (2.0, -16.0)), item=0)),
        (0.44, dict(hands=(("grip", 0, 0), POUCH), item=1)),
        (0.58, dict(hands=(("grip", 0, 0), ("mag", 0, -1)), item=0)),
        (0.68, dict(gun=((1.5, -1.5), -0.12), hands=(("grip", 0, 0), ("handle", 4, 1)))),
        (0.76, dict(hands=(("grip", 0, 0), ("handle", 2, 8)))),
        (0.8, dict(hands=(("grip", 0, 0), lid))),
        (0.88, dict(hands=(("grip", 0, 0), ("handle", 0, 0)))),
        (0.92, dict(hands=(("grip", 0, 0), ("handle", -6, 0)))),
        (1.0, dict(gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)))),
    ]


def reload_tube():
    """A round from the back, pushed into the front of the tube, then the lock."""
    k = dict(kind="long")
    return [
        (0.0, dict(k, gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)), item=0)),
        (0.12, dict(gun=((2.0, 0.0), 0.35), hands=(("grip", 0, 0), POUCH), item=3)),
        (0.3, dict(hands=(("grip", 0, 0), ("muzzle", 6, 4)))),
        (0.48, dict(hands=(("grip", 0, 0), ("muzzle", -2, 1)), item=0)),
        (0.62, dict(hands=(("grip", 0, 0), ("fore", 0, 0)))),
        (0.78, dict(gun=((2.0, -0.5), 0.05), hands=(("grip", 0, 0), ("fore", -3, 0)))),
        (1.0, dict(gun=HOLD, hands=(("grip", 0, 0), ("fore", 0, 0)))),
    ]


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
    rifle = (0.06, 0.12, 0.58, 0.66, 0.8)
    keyed_action(arm, "reload_rifle", reload_mag("rifle", rifle), seconds=2.2)
    keyed_action(arm, "reload_smg", reload_mag("pistol", (0.06, 0.12, 0.6, None, 0.78)), seconds=1.8)
    keyed_action(arm, "reload_pistol", reload_mag("pistol", (0.08, 0.14, 0.62, 0.7, 0.86)), seconds=1.4)
    keyed_action(arm, "reload_belt", reload_belt(), seconds=4.5)
    keyed_action(arm, "reload_bolt", reload_bolt(), seconds=3.2)
    keyed_action(arm, "reload_shells", reload_shells(6), seconds=3.0)
    keyed_action(arm, "reload_break", reload_break("shotgun", (0.5, 0.62), 2), seconds=2.0)
    keyed_action(arm, "reload_grenade", reload_break("long", (0.58,), 3), seconds=2.2)
    keyed_action(arm, "reload_cylinder", reload_cylinder(), seconds=2.4)
    keyed_action(arm, "reload_tube", reload_tube(), seconds=3.5)
    arm.animation_data.action = bpy.data.actions["run"]
    bpy.ops.wm.save_as_mainfile(filepath=os.path.join(HERE, "soldier.blend"))


main()

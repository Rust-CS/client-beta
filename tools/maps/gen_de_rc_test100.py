#!/usr/bin/env python3
"""Generates de_rc_test100.map: a maximum-size GoldSrc test arena for 100 players.

Run:  python3 gen_de_rc_test100.py > de_rc_test100.map
Compile with a GoldSrc compiler (hlcsg / hlbsp / hlvis / hlrad); textures come from
halflife.wad and cs_dust.wad.

The playable area is the full +-4064 square (the engine's +-4096 limit minus 32-unit
walls). Zones (see ZONES at the bottom) are laid out on an 8x8 grid of 1016-unit tiles.
"""
import math
import sys

LIMIT = 4096
WALL = 32
HALF = LIMIT - WALL            # 4064
TILE = 2 * HALF // 8           # 1016
FLOOR_DEPTH = 256              # floor slab thickness; pits are carved from it
CEIL = 3072                    # sky ceiling height

import os
# WAD_DIR lets the compiler find the wads; the game only uses their file names.
_WAD_DIR = os.environ.get("WAD_DIR", r"\sierra\half-life\valve")
WADS = f"{_WAD_DIR}/halflife.wad;{_WAD_DIR}/cs_dust.wad;"

FLOOR = "SandRoad"
WALLTEX = "csSandWall2"
TRIM = "SandTrim"
CRATES = ["MltryCrteSd", "MltryCrteSd2", "SandCrtLrgSd", "SandCrtSmSd"]

brushes_world = []
entities = []


def sub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def cross(a, b):
    return (a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0])


def dot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def fmt(v):
    return " ".join(str(int(x)) if float(x).is_integer() else f"{x:.3f}" for x in v)


def face_line(pts, tex, scale=1.0):
    n = cross(sub(pts[2], pts[0]), sub(pts[1], pts[0]))
    ax = max(range(3), key=lambda i: abs(n[i]))
    if ax == 2:
        u, v = (1, 0, 0), (0, -1, 0)
    elif ax == 0:
        u, v = (0, 1, 0), (0, 0, -1)
    else:
        u, v = (1, 0, 0), (0, 0, -1)
    p = " ".join(f"( {fmt(q)} )" for q in pts[:3])
    return f"{p} {tex} [ {fmt(u)} 0 ] [ {fmt(v)} 0 ] 0 {scale} {scale}"


def poly_brush(verts, faces, tex):
    """faces: list of vertex-index lists (>=3 points, convex). tex: str or per-face list."""
    c = tuple(sum(v[i] for v in verts) / len(verts) for i in range(3))
    lines = []
    for idx, face in enumerate(faces):
        pts = [verts[i] for i in face[:3]]
        n = cross(sub(pts[2], pts[0]), sub(pts[1], pts[0]))
        if dot(n, sub(c, pts[0])) > 0:
            pts = [pts[0], pts[2], pts[1]]
        t = tex[idx] if isinstance(tex, list) else tex
        lines.append(face_line(pts, t))
    return "{\n" + "\n".join(lines) + "\n}"


def box_b(x0, y0, z0, x1, y1, z1, tex, per_face=None):
    assert x1 > x0 and y1 > y0 and z1 > z0, (x0, y0, z0, x1, y1, z1)
    for v in (x0, y0, z0, x1, y1, z1):
        assert -LIMIT <= v <= LIMIT, v
    verts = [(x0, y0, z0), (x1, y0, z0), (x1, y1, z0), (x0, y1, z0),
             (x0, y0, z1), (x1, y0, z1), (x1, y1, z1), (x0, y1, z1)]
    faces = [[4, 5, 6, 7], [0, 3, 2, 1], [0, 4, 7, 3], [1, 2, 6, 5], [0, 1, 5, 4], [3, 7, 6, 2]]
    names = ["top", "bottom", "west", "east", "south", "north"]
    texs = [(per_face or {}).get(n, tex) for n in names]
    return poly_brush(verts, faces, texs)


detail_brushes = []


def box(*args, **kw):
    """World brush; small props become func_detail so they do not split the vis tree
    (a huge open arena full of tiny solids overflows hlvis' portal limits otherwise)."""
    x0, y0, z0, x1, y1, z1, tex = args[:7]
    brush = box_b(*args, **kw)
    small = max(x1 - x0, y1 - y0) <= 400 and tex != "sky" and not tex.startswith("!")
    (detail_brushes if small else brushes_world).append(brush)


def wedge_b(x0, y0, x1, y1, h, run_axis, rising, tex, base=-8):
    """Ramp: rises by h (from z=0) along run_axis ('x' or 'y'); rising=+1 toward the max side."""
    lo, hi = (x0, x1) if run_axis == "x" else (y0, y1)
    a, b = (lo, hi) if rising > 0 else (hi, lo)   # a = low end, b = high end
    def p(r, o, z):
        return (r, o, z) if run_axis == "x" else (o, r, z)
    o0, o1 = (y0, y1) if run_axis == "x" else (x0, x1)
    verts = [p(a, o0, base), p(b, o0, base), p(b, o1, base), p(a, o1, base),
             p(a, o0, 0), p(a, o1, 0), p(b, o0, h), p(b, o1, h)]
    faces = [[0, 3, 2, 1], [0, 4, 6, 1], [3, 2, 7, 5], [0, 3, 5, 4], [1, 2, 7, 6], [4, 5, 7, 6]]
    return poly_brush(verts, faces, tex)


def wedge(*args, **kw):
    detail_brushes.append(wedge_b(*args, **kw))


def entity(cls, props=None, brush_list=None):
    props = props or {}
    lines = ["{", f'"classname" "{cls}"']
    for k, v in props.items():
        lines.append(f'"{k}" "{v}"')
    if brush_list:
        lines.extend(brush_list)
    lines.append("}")
    entities.append("\n".join(lines))


def point(cls, origin, **props):
    entity(cls, {"origin": fmt(origin), **props})


def tile_center(ix, iy):
    return (-HALF + TILE * (ix + 0.5), -HALF + TILE * (iy + 0.5))


def tile_bounds(ix, iy):
    x0 = -HALF + TILE * ix
    y0 = -HALF + TILE * iy
    return x0, y0, x0 + TILE, y0 + TILE



# ====================================================================== v2 layout helpers
SAND, CONC, TRIM, WTEX = "SandRoad", "SandCCrete", "SandTrim", "csSandWall2"
WINDOW = "SandWllWndw"
LAB = "LAB1_FLOOR2"
HAZ = "STRIPES1"
ZONE_COLOURS = {}           # zone name -> floor/pylon texture


def paving(x0, y0, x1, y1, tex):
    """Thin coloured floor slab on top of the base floor (z 0..2)."""
    box(x0, y0, 0, x1, y1, 2, tex)


def zone(name, x0, y0, x1, y1, colour, text=None, pylons=True, floor=None, h=700):
    """Names a zone: entry message (HudTextPro), coloured pylons in the corners, optional paving."""
    ZONE_COLOURS[name] = colour
    if floor:
        paving(x0, y0, x1, y1, floor)
    entity("trigger_multiple", {"message": text or name, "wait": "10"},
           [box_b(x0, y0, 0, x1, y1, 192, "AAATRIGGER")])
    if pylons:
        for px, py in ((x0 + 8, y0 + 8), (x1 - 72, y0 + 8), (x0 + 8, y1 - 72), (x1 - 72, y1 - 72)):
            box(px, py, 0, px + 64, py + 64, h, colour)


def road(x0, y0, x1, y1, colour):
    """A 48-unit-wide coloured stripe on the floor from (x0,y0) to (x1,y1), axis aligned."""
    if abs(x1 - x0) >= abs(y1 - y0):
        box(min(x0, x1), y0 - 24, 0, max(x0, x1), y0 + 24, 3, colour)
    else:
        box(x0 - 24, min(y0, y1), 0, x0 + 24, max(y0, y1), 3, colour)


def wall_with_gaps(x0, y0, x1, y1, h, tex, gaps=(), lintel=24, thick=32):
    """Straight wall from (x0,y0) to (x1,y1) along one axis with door gaps (start, width, height)."""
    along_x = abs(x1 - x0) >= abs(y1 - y0)
    a0, a1 = (min(x0, x1), max(x0, x1)) if along_x else (min(y0, y1), max(y0, y1))
    c = y0 if along_x else x0

    def seg(lo, hi, z0, z1_):
        if hi - lo <= 0 or z1_ - z0 <= 0:
            return
        if along_x:
            box(lo, c, z0, hi, c + thick, z1_, tex)
        else:
            box(c, lo, z0, c + thick, hi, z1_, tex)

    cur = a0
    for start, width, height in sorted(gaps):
        seg(cur, a0 + start, 0, h)
        seg(a0 + start, a0 + start + width, height, h)      # lintel above the opening
        cur = a0 + start + width
    seg(cur, a1, 0, h)


def building(x0, y0, x1, y1, h, tex, gaps_s=(), gaps_n=(), gaps_w=(), gaps_e=(), roof=True,
             inner_lights=3, light="255 235 200 300"):
    """Walls with openings on each side, a roof and evenly spaced ceiling lights."""
    wall_with_gaps(x0, y0, x1, y0, h, tex, gaps_s)
    wall_with_gaps(x0, y1 - 32, x1, y1 - 32, h, tex, gaps_n)
    wall_with_gaps(x0, y0 + 32, x0, y1 - 32, h, tex, gaps_w)
    wall_with_gaps(x1 - 32, y0 + 32, x1 - 32, y1 - 32, h, tex, gaps_e)
    if roof:
        box(x0, y0, h, x1, y1, h + 32, TRIM)
    for i in range(inner_lights):
        for j in range(2):
            point("light", (x0 + (x1 - x0) * (i + 1) / (inner_lights + 1),
                            y0 + (y1 - y0) * (j + 1) / 3, h - 32), _light=light)


def columns(x0, y0, x1, y1, step, h, tex=TRIM, size=48):
    x = x0
    while x <= x1:
        box(x, y0, 0, x + size, y0 + size, h, tex)
        box(x, y1 - size, 0, x + size, y1, h, tex)
        x += step


# ====================================================================== shell and floor
PITS = {(0, 1)}


def shell():
    z0, z1 = -FLOOR_DEPTH - 32, CEIL + WALL
    box(-LIMIT, -LIMIT, z0, -HALF, LIMIT, z1, "sky")
    box(HALF, -LIMIT, z0, LIMIT, LIMIT, z1, "sky")
    box(-HALF, -LIMIT, z0, HALF, -HALF, z1, "sky")
    box(-HALF, HALF, z0, HALF, LIMIT, z1, "sky")
    box(-HALF, -HALF, CEIL, HALF, HALF, z1, "sky")
    # One big floor with the pool pit (tile 0,1) cut out of it. Few, large floor brushes keep the
    # BSP tree from slicing the open air into a grid of tiny leaves.
    px0, py0, px1, py1 = tile_bounds(0, 1)
    brushes_world.append(box_b(-HALF, -HALF, -FLOOR_DEPTH, HALF, py0, 0, SAND))
    brushes_world.append(box_b(-HALF, py1, -FLOOR_DEPTH, HALF, HALF, 0, SAND))
    brushes_world.append(box_b(px1, py0, -FLOOR_DEPTH, HALF, py1, 0, SAND))
    brushes_world.append(box_b(px0, py0, -FLOOR_DEPTH - 32, px1, py1, -FLOOR_DEPTH, SAND))


# ====================================================================== zones
def spawns():
    cols, rows = 10, 5
    for r in range(rows):
        for c in range(cols):
            x = -288 + c * 64
            y = HALF - 300 - r * 64
            point("info_player_start", (x, y, 36), angles="0 270 0")           # CT, north
            point("info_player_deathmatch", (x, -y, 36), angles="0 90 0")      # T, south
    for sgn, colour, name in ((-1, "RED", "T SPAWN"), (1, "GLASSBLUE1", "CT SPAWN")):
        y_in, y_out = sgn * (HALF - 40), sgn * (HALF - 760)
        ylo, yhi = sorted((y_in, y_out))
        zone(name, -700, ylo, 700, yhi, colour, f"{name} + BUY ZONE", floor=CONC)
        entity("func_buyzone", {}, [box_b(-700, ylo, 0, 700, yhi, 192, "AAATRIGGER")])
        # rear wall and side walls with an opening toward the map
        wall_with_gaps(-700, y_in - (32 if sgn > 0 else 0), 700, y_in - (32 if sgn > 0 else 0), 224, WTEX)
        # front fence: two exits, 320 wide, plus a pass-through slot
        fy = y_out
        wall_with_gaps(-700, fy, 700, fy, 96, TRIM, gaps=[(120, 320, 96), (860, 320, 96)])
        for sx in (-700, 668):
            box(sx, ylo, 0, sx + 32, yhi, 128, WTEX)


def plaza():
    import random
    rng = random.Random(1016)
    zone("PLAZA", -1100, -1100, 1100, 1100, "YELLOW", "PLAZA - open field, 100-player fights", floor=CONC)
    # central monument: stepped plinth with a column
    box(-160, -160, 0, 160, 160, 24, TRIM)
    box(-112, -112, 24, 112, 112, 48, TRIM)
    box(-48, -48, 48, 48, 48, 360, WTEX)
    placed = []
    for _ in range(80):
        s = rng.choice([48, 64, 96, 128])
        x = rng.randrange(-1000, 1000 - s, 16)
        y = rng.randrange(-1000, 1000 - s, 16)
        if abs(x) < 360 and abs(y) < 360:
            continue
        if any(abs(x - px) < s + ps + 80 and abs(y - py) < s + ps + 80 for px, py, ps in placed):
            continue
        placed.append((x, y, s))
        box(x, y, 0, x + s, y + s, s, rng.choice(CRATES))
    for k in range(8):
        a = k * math.pi / 4 + math.pi / 8
        cx, cy = int(850 * math.cos(a)), int(850 * math.sin(a))
        box(cx - 40, cy - 40, 0, cx + 40, cy + 40, 192, WTEX)
    entity("func_buyzone", {}, [box_b(-360, -360, 0, 360, 360, 192, "AAATRIGGER")])
    # coloured roads to every zone: stripes leave the plaza along the axes
    road(0, 1100, 0, 3300, "GLASSBLUE1")      # to CT spawn
    road(0, -1100, 0, -3300, "RED")           # to T spawn
    road(1100, 0, 2540, 0, "YELLOW")          # to site A (east)
    road(-1100, 0, -2540, 0, "RED")           # to site B (west)


def bombsite(label, cx, cy, colour):
    zone(f"SITE {label}", cx - 520, cy - 520, cx + 520, cy + 520, colour,
         f"BOMBSITE {label} - plant and defuse", floor=CONC)
    entity("func_bomb_target", {}, [box_b(cx - 300, cy - 300, 0, cx + 300, cy + 300, 192, "AAATRIGGER")])
    box(cx - 300, cy - 300, 0, cx + 300, cy + 300, 4, HAZ)
    # compound walls (entrances on all four sides) and cover
    h = 192
    for sgn in (-1, 1):
        wall_with_gaps(cx - 480, cy + sgn * 480 - (0 if sgn > 0 else 0), cx + 480, cy + sgn * 480, h, WTEX,
                       gaps=[(380, 220, 160)])
        wall_with_gaps(cx + sgn * 480, cy - 480, cx + sgn * 480, cy + 480, h, WTEX, gaps=[(380, 220, 160)])
    for dx, dy, s in ((-200, -200, 96), (130, -200, 64), (-200, 130, 64), (110, 110, 128)):
        box(cx + dx, cy + dy, 4, cx + dx + s, cy + dy + s, 4 + s, CRATES[(dx + dy) % 4])
    point("light", (cx, cy, 300), _light="255 245 220 500")


def sites():
    bombsite("A", 2540, 508, "YELLOW")
    bombsite("B", -2540, 508, "RED")


def movement_lab():
    x0, y0 = 1200, -3900
    zone("MOVEMENT LAB", x0, y0, 3700, -1000, "WHITE", "MOVEMENT LAB - stairs, ramps, jumps, tunnels, ladder",
         floor=LAB, pylons=True)
    # stairs: 8 / 16 / 18 (walkable), 20 / 24 (jump)
    for i, h in enumerate((8, 16, 18, 20, 24)):
        by = y0 + 100 + i * 170
        for s in range(10):
            box(x0 + 60, by, 0, x0 + 60 + 32 * (s + 1), by + 128, h * (s + 1), CONC)
    # ramps 15 / 30 / 45 / 60 degrees
    rx = x0 + 520
    for i, ang in enumerate((15, 30, 45, 60)):
        run = int(256 / math.tan(math.radians(ang)))
        by = y0 + 100 + i * 300
        wedge(rx, by, rx + run, by + 256, 256, "x", 1, TRIM)
        box(rx + run, by, 0, rx + run + 64, by + 256, 256, CONC)
        box(rx - 16, by, 0, rx, by + 256, 24, "YELLOW")
    # gap jumps (platform tops at 96)
    gx, gy = x0 + 60, y0 + 1450
    x = gx
    box(x, gy, 0, x + 192, gy + 192, 96, CONC)
    x += 192
    for gap in (128, 160, 192, 224, 256):
        x += gap
        box(x, gy, 0, x + 192, gy + 192, 96, CONC)
        x += 192
    # height pillars
    for i, h in enumerate((18, 36, 45, 54, 64, 72)):
        box(x0 + 60 + i * 160, y0 + 1800, 0, x0 + 60 + i * 160 + 128, y0 + 1928, h, "MltryCrteTp")
    # crouch tunnels: clearances 34 / 36 / 48 / 64 / 72 / 74
    ty = y0 + 2100
    for i, clr in enumerate((34, 36, 48, 64, 72, 74)):
        tx = x0 + 60 + i * 200
        box(tx, ty, clr, tx + 160, ty + 256, clr + 32, CONC)
        box(tx, ty, 0, tx + 16, ty + 256, clr, CONC)
        box(tx + 144, ty, 0, tx + 160, ty + 256, clr, CONC)
    # narrow slots 30 / 32 / 34 / 36 / 40 / 48
    wy = y0 + 2500
    for i, wd in enumerate((30, 32, 34, 36, 40, 48)):
        wx = x0 + 60 + i * 220
        box(wx, wy, 0, wx + 80, wy + 200, 128, WTEX)
        box(wx + 80 + wd, wy, 0, wx + 160 + wd, wy + 200, 128, WTEX)
    # ladder tower
    lx, ly = x0 + 1750, y0 + 200
    box(lx, ly, 0, lx + 128, ly + 16, 512, WTEX)
    box(lx - 160, ly - 160, 512, lx + 128, ly, 528, CONC)
    entity("func_ladder", {}, [box_b(lx + 48, ly - 8, 0, lx + 80, ly, 512, "AAATRIGGER")])
    # speed track: 2000 units straight, marked every 250
    for k in range(9):
        box(x0 + 300 + k * 250, y0 + 900, 0, x0 + 300 + k * 250 + 8, y0 + 1000, 3, "RED" if k % 2 else "YELLOW")


def water_pool():
    x0, y0, x1, y1 = tile_bounds(0, 1)
    zone("POOL", x0, y0, x1, y1, "GLASSBLUE1", "POOL - swim, drown, stairs out", pylons=False)
    brushes_world.append(box_b(x0, y0, -FLOOR_DEPTH, x1, y1, -8, "!WATERBLUE"))
    wedge(x0, y0 + 64, x0 + 1000, y0 + 320, FLOOR_DEPTH, "x", -1, CONC, base=-FLOOR_DEPTH - 8)
    bx, by = x1 + 160, y0 + 200
    zone("SLIME", bx, by, bx + 400, by + 400, "GLASSGREEN", "SLIME BASIN - damaging liquid", pylons=False)
    box(bx, by, 0, bx + 400, by + 16, 96, TRIM)
    box(bx, by + 384, 0, bx + 400, by + 400, 96, TRIM)
    box(bx, by, 0, bx + 16, by + 400, 96, TRIM)
    box(bx + 384, by, 0, bx + 400, by + 400, 96, TRIM)
    brushes_world.append(box_b(bx + 16, by + 16, 8, bx + 384, by + 384, 72, "!TOXICGRN"))


def fall_tower():
    x0, y0, x1, y1 = tile_bounds(0, 7)
    zone("FALL TOWER", x0, y0, x1, y1, "BLACK", "FALL TOWER - ledges at 128..2048, fall damage", floor=LAB)
    tx, ty = x0 + 100, y0 + 500
    box(tx, ty, 0, tx + 128, ty + 16, 2048, WTEX)
    entity("func_ladder", {}, [box_b(tx + 48, ty - 8, 0, tx + 80, ty, 2048, "AAATRIGGER")])
    for i, h in enumerate((128, 256, 384, 512, 768, 1024, 1536, 2048)):
        lx = tx + 160 + (i % 4) * 160
        ly = ty - 64 - (i // 4) * 320
        box(lx, ly - 128, h - 8, lx + 128, ly + 64, h, TRIM)
        box(lx + 48, ly - 128, 0, lx + 80, ly - 96, h - 8, CONC)
    # numbered height boards at the foot: bars = height / 128
    for i in range(8):
        box(x0 + 40 + i * 24, y0 + 60, 0, x0 + 56 + i * 24, y0 + 76, 40 + i * 24, "YELLOW" if i % 2 else "RED")


ARMOURY = [("mp5navy", 0), ("tmp", 1), ("p90", 2), ("mac10", 3), ("ak47", 4), ("sg552", 5), ("m4a1", 6),
           ("aug", 7), ("scout", 8), ("g3sg1", 9), ("awp", 10), ("m3", 11), ("xm1014", 12), ("m249", 13),
           ("flashbang", 14), ("hegrenade", 15), ("vest", 16), ("vesthelm", 17), ("smokegrenade", 18)]


def arsenal():
    x0, y0, x1, y1 = 1000, 1500, 2500, 2300
    zone("ARSENAL", x0, y0, x1, y1, "RED", "ARSENAL - every weapon and item (walk over to take)", pylons=False,
         floor=LAB)
    building(x0, y0, x1, y1, 224, WTEX, gaps_s=[(300, 256, 176), (900, 256, 176)], inner_lights=4,
             light="255 255 255 450")
    # display tables with armoury entities, two rows facing each other
    for row, ry in enumerate((y0 + 140, y0 + 420)):
        box(x0 + 90, ry, 0, x1 - 90, ry + 100, 28, TRIM)
    for i, (name, item) in enumerate(ARMOURY):
        row, col = divmod(i, 10)
        point("armoury_entity", (x0 + 140 + col * 130, y0 + 190 + row * 280, 40), item=str(item), count="1",
              angles="0 90 0")
    entity("func_buyzone", {}, [box_b(x0 + 32, y0 + 32, 0, x1 - 32, y1 - 32, 192, "AAATRIGGER")])


def mechanics_hall():
    x0, y0, x1, y1 = -3500, 1500, -1700, 2700
    zone("MECHANICS", x0, y0, x1, y1, "WHITE", "MECHANICS - doors, buttons, lights, breakables, relays",
         pylons=False, floor=LAB)
    building(x0, y0, x1, y1, 256, WTEX, gaps_s=[(700, 200, 160)], inner_lights=3, light="255 245 220 350")
    # sliding door across the south opening is a separate brush entity, opened by a button
    entity("func_door", {"targetname": "rc_door", "angles": "0 0 0", "speed": "120", "wait": "4", "lip": "8"},
           [box_b(x0 + 700, y0 + 8, 0, x0 + 900, y0 + 24, 160, "SandWllDoor")])
    entity("func_button", {"target": "rc_door", "angles": "0 0 0", "speed": "5", "wait": "1", "lip": "2",
                           "spawnflags": "256"},
           [box_b(x0 + 940, y0 - 16, 64, x0 + 980, y0, 112, "+0BUTTON1")])
    # inner room: a door that opens through a relay + multi_manager sequence
    box(x0 + 100, y0 + 400, 0, x0 + 800, y0 + 432, 192, WTEX)
    box(x0 + 1000, y0 + 400, 0, x0 + 1700, y0 + 432, 192, WTEX)
    entity("func_door", {"targetname": "rc_seq_door", "angles": "0 0 0", "speed": "80", "wait": "-1", "lip": "4"},
           [box_b(x0 + 800, y0 + 404, 0, x0 + 1000, y0 + 428, 160, "SandWllDoor2")])
    entity("func_button", {"target": "rc_seq", "angles": "0 0 0", "speed": "5", "wait": "6", "spawnflags": "256"},
           [box_b(x0 + 860, y0 + 372, 64, x0 + 900, y0 + 400, 112, "+0BUTTON1")])
    entity("multi_manager", {"targetname": "rc_seq", "rc_seq_door": "0", "rc_lamp": "1.5", "rc_boom_door": "3"})
    entity("func_door_rotating", {"targetname": "rc_boom_door", "angles": "0 0 0", "speed": "90", "distance": "90",
                                  "wait": "3", "origin": fmt((x0 + 1500, y0 + 700, 100))},
           [box_b(x0 + 1480, y0 + 700, 0, x0 + 1640, y0 + 716, 192, "SandWllDoor")])
    # switchable lamp (light with style toggled by a button)
    point("light", (x0 + 400, y0 + 700, 220), targetname="rc_lamp", _light="255 255 255 600")
    entity("func_button", {"target": "rc_lamp", "angles": "0 0 0", "speed": "5", "wait": "0.5", "spawnflags": "256"},
           [box_b(x0 + 400, y0 + 432, 64, x0 + 440, y0 + 448, 112, "+0BUTTON1")])
    # one-shot and repeatable triggers with messages
    entity("trigger_once", {"message": "trigger_once: this message appears once"},
           [box_b(x0 + 100, y0 + 900, 0, x0 + 400, y0 + 1100, 128, "AAATRIGGER")])
    box(x0 + 100, y0 + 900, 0, x0 + 400, y0 + 1100, 4, "RED")
    entity("trigger_multiple", {"message": "trigger_multiple: repeats every 3 s", "wait": "3"},
           [box_b(x0 + 500, y0 + 900, 0, x0 + 800, y0 + 1100, 128, "AAATRIGGER")])
    box(x0 + 500, y0 + 900, 0, x0 + 800, y0 + 1100, 4, "YELLOW")
    # breakables: every material, plus glass panes
    mats = ["glass", "wood", "metal", "flesh", "cinder", "tile", "computer", "unbreakable glass", "rock"]
    for i, mat in enumerate(range(9)):
        entity("func_breakable", {"material": str(mat), "health": "40", "rendermode": "2" if mat == 0 else "0",
                                  "renderamt": "140" if mat == 0 else "255"},
               [box_b(x0 + 900 + i * 90, y0 + 900, 0, x0 + 980 + i * 90, y0 + 940, 128,
                      "GLASS_BRIGHT" if mat in (0, 7) else CRATES[i % 4])])


def lighting_rooms():
    x0, y0 = -3200, -3900
    zone("LIGHT LAB", x0, y0, x0 + 2200, y0 + 700, "WHITE", "LIGHT LAB - bright, dark, red, blue", pylons=False)
    for i, light in enumerate(("255 255 255 900", None, "255 40 40 450", "40 90 255 450")):
        bx = x0 + 20 + i * 540
        building(bx, y0 + 20, bx + 500, y0 + 660, 192, WTEX, gaps_s=[(160, 160, 150)], inner_lights=0)
        if light:
            point("light", (bx + 250, y0 + 340, 160), _light=light)
            point("light", (bx + 250, y0 + 520, 160), _light=light)


def shooting_range():
    x = HALF - 360
    zone("RANGE", x, -3000, HALF, 3000, "YELLOW", "SHOOTING RANGE - distance marks every 500", pylons=False)
    box(x - 32, -3000, 0, x, 3000, 192, TRIM)
    for k, y in enumerate(range(-2800, 3000, 500)):
        box(x, y - 8, 0, HALF - 32, y + 8, 3, "YELLOW" if k % 2 else "RED")
        entity("func_breakable", {"material": "1", "health": "100"},
               [box_b(HALF - 150, y - 28, 0, HALF - 100, y + 28, 160, "SandCrtLrgSd")])


def physics_yard():
    x0, y0 = -2032, -2032
    zone("PHYSICS", x0, y0, x0 + 1000, y0 + 1000, "BLACK", "PHYSICS - pushable crates, ice, glass wall", floor=CONC,
         pylons=False)
    for i in range(6):
        entity("func_pushable", {"health": "100"},
               [box_b(x0 + 560 + (i % 3) * 120, y0 + 60 + (i // 3) * 120, 0,
                      x0 + 656 + (i % 3) * 120, y0 + 156 + (i // 3) * 120, 96, CRATES[i % 4])])
    for i, (mat, amt) in enumerate((("0", 60), ("0", 120), ("0", 200), ("1", 255), ("2", 255), ("3", 255))):
        entity("func_breakable", {"material": mat, "health": "30", "rendermode": "2" if mat == "0" else "0",
                                  "renderamt": str(amt)},
               [box_b(x0 + 40 + i * 140, y0 + 700, 0, x0 + 72 + i * 140, y0 + 900, 128,
                      "GLASS_BRIGHT" if mat == "0" else CRATES[i % 4])])


def mover_yard():
    x0, y0 = 2032, 1016 + 1016
    zone("MOVERS", x0, y0, x0 + 1000, y0 + 1000, "GLASSGREEN", "MOVERS - train, elevator, conveyor, spinner", pylons=False)
    box(x0 + 40, y0 + 40, 0, x0 + 300, y0 + 60, 640, WTEX)
    entity("func_plat", {"targetname": "rc_plat", "height": "512", "speed": "100"},
           [box_b(x0 + 60, y0 + 70, 0, x0 + 280, y0 + 260, 12, CONC)])
    pts = [(x0 + 450, y0 + 100), (x0 + 900, y0 + 100), (x0 + 900, y0 + 500), (x0 + 450, y0 + 500)]
    for i, (px, py) in enumerate(pts):
        point("path_corner", (px, py, 120), targetname=f"rc_path{i}", target=f"rc_path{(i + 1) % 4}", speed="120")
    entity("func_train", {"targetname": "rc_train", "target": "rc_path0", "speed": "120", "dmg": "20"},
           [box_b(pts[0][0] - 64, pts[0][1] - 64, 104, pts[0][0] + 64, pts[0][1] + 64, 136, TRIM)])
    entity("func_conveyor", {"speed": "100", "angles": "0 90 0", "spawnflags": "1"},
           [box_b(x0 + 40, y0 + 700, 0, x0 + 300, y0 + 900, 8, SAND)])
    entity("func_rotating", {"speed": "60", "spawnflags": "65", "dmg": "20", "origin": fmt((x0 + 700, y0 + 800, 64))},
           [box_b(x0 + 540, y0 + 792, 56, x0 + 860, y0 + 808, 72, TRIM)])


def effects_park():
    x0, y0 = 2032, 3048 - 1016 + 1016
    x0, y0 = 2032, 3048
    x0, y0 = 1016, 3048 - 0
    x0, y0 = 2100, 2900
    zone("EFFECTS", x0, y0, x0 + 1200, y0 + 1000, "YELLOW", "EFFECTS - lights, sparks, beams (client side)", pylons=False)
    for i, col in enumerate(("255 0 0", "0 255 0", "0 0 255", "255 255 0", "255 0 255", "0 255 255")):
        point("light", (x0 + 150 + i * 180, y0 + 300, 120), _light=f"{col} 300")
        box(x0 + 120 + i * 180, y0 + 270, 0, x0 + 180 + i * 180, y0 + 330, 120, WTEX)
    for i in range(4):
        point("env_spark", (x0 + 200 + i * 220, y0 + 700, 80), MaxDelay="1", spawnflags="32")
    point("env_beam", (x0 + 100, y0 + 850, 120), targetname="beam_a", texture="sprites/laserbeam.spr",
          LightningStart="beam_a", LightningEnd="beam_b", BoltWidth="20", life="0", renderamt="200",
          rendercolor="80 160 255", spawnflags="1")
    point("info_target", (x0 + 1000, y0 + 850, 120), targetname="beam_b")


def teleports():
    x0, y0 = -400, 1300
    zone("TELEPORTS", x0, y0, x0 + 800, y0 + 400, "GLASSBLUE1", "TELEPORT PADS (need server support)", pylons=False)
    dests = [("t_spawn", (0, -3700, 40)), ("ct_spawn", (0, 3700, 40)), ("site_a", (2540, 508, 40)),
             ("site_b", (-2540, 508, 40)), ("lab", (1800, -3000, 40)), ("tower", (-3800, 3800, 140))]
    for i, (name, dest) in enumerate(dests):
        px = x0 + 40 + (i % 3) * 250
        py = y0 + 40 + (i // 3) * 170
        box(px, py, 0, px + 128, py + 128, 4, "YELLOW")
        entity("trigger_teleport", {"target": f"tp_{name}"},
               [box_b(px + 8, py + 8, 4, px + 120, py + 120, 96, "AAATRIGGER")])
        point("info_teleport_destination", dest, targetname=f"tp_{name}", angles="0 90 0")
    point("info_teleport_destination", (0, 1700, 40), targetname="tp_home", angles="0 90 0")


def build():
    shell()
    spawns()
    plaza()
    sites()
    movement_lab()
    water_pool()
    fall_tower()
    arsenal()
    mechanics_hall()
    lighting_rooms()
    shooting_range()
    physics_yard()
    mover_yard()
    effects_park()
    teleports()
    point("light_environment", (0, 0, 2000), _light="255 250 235 220", pitch="-55", angles="0 35 0")
    world = ['"classname" "worldspawn"', '"mapversion" "220"', f'"wad" "{WADS}"', '"skyname" "des"',
             '"message" "RustClient 100-player test arena"', '"MaxRange" "8192"']
    out = ["{", *world, *brushes_world, "}"]
    out.extend(entities)
    for i in range(0, len(detail_brushes), 200):
        out.append("{\n\"classname\" \"func_detail\"\n" + "\n".join(detail_brushes[i:i + 200]) + "\n}")
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    sys.stdout.write(build())

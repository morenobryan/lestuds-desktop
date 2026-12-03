#!/usr/bin/env python3
"""Cut the Icon Composer layers and icon.json out of the carved icon SVGs.

Run: python3 scripts/make-icon-layers.py
Writes assets/icon/Lestuds.icon and LestudsDev.icon (inputs for `actool`; see bundle.sh).
The system applies the squircle mask, shadow and glass, so the layers carry no
squircle, no background and no baked drop shadows; the desk art is scaled so the old
824-point squircle fills the 1024 canvas.
"""
import json, os, re

root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "crates", "lestuds-desktop", "assets", "icon")
SCALE = 1024 / 824
HEAD = '<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">'
# map old squircle space (100..924) to the full 1024 canvas
FIT = f'<g transform="scale({SCALE:.5f}) translate(-100 -100)">'


def search(pattern, text, src):
    m = re.search(pattern, text, re.S)
    if m is None:
        raise SystemExit(f"make-icon-layers: pattern {pattern!r} not found in {src}; "
                         "has the source icon SVG changed?")
    return m


def desk_layer(src):
    with open(os.path.join(root, src)) as f:
        s = f.read()
    m = search(r'<g transform="translate\(15 -48\.5\) scale\(0\.9803\)">(.*?)</g>', s, src)
    body = m.group(1)
    # drop baked shadows (black paths with a filter)
    body = re.sub(r'<path [^>]*filter="[^"]*"[^>]*></path>', "", body)
    lt = search(r'<linearGradient id="[^"]*-lt".*?</linearGradient>', s, src).group(0)
    lt_id = search(r'id="([^"]*-lt)"', lt, src).group(1)
    body = body.replace(lt_id, "lt")
    lt = lt.replace(lt_id, "lt")
    return f'{HEAD}<defs>{lt}</defs>{FIT}<g transform="translate(15 -48.5) scale(0.9803)">{body}</g></g></svg>\n'


def tape_layer():
    ox, oy = 520, 1020
    def poly(a, b, fill):
        # stripe between offsets a..b across the band, along the (1,-1)*500 direction
        def p(off, along):
            return (ox + 70 * off + 500 * along, oy + 70 * off - 500 * along)
        c = [p(a, 0), p(a, 1), p(b, 1), p(b, 0)]
        d = "M" + "L".join(f"{x:.1f},{y:.1f}" for x, y in c) + "Z"
        return f'<path d="{d}" fill="{fill}"/>'
    stripes = poly(0, .34, "#FFC21A") + poly(.34, .67, "#1B1B1E") + poly(.67, 1.0, "#FFC21A")
    # extend each end a little so the mask edge never shows a seam
    return f'{HEAD}{FIT}<g transform="translate(-40 40)">{stripes}</g></g></svg>\n'


def write_icon(name, fill, dark_fill, layers):
    d = os.path.join(root, name)
    os.makedirs(os.path.join(d, "Assets"), exist_ok=True)
    glayers = []
    for fname, svg in layers:
        with open(os.path.join(d, "Assets", fname), "w") as f:
            f.write(svg)
        glayers.append({"image-name": fname, "name": fname.rsplit(".", 1)[0], "glass": False,
                        "position": {"scale": 1, "translation-in-points": [0, 0]}})
    icon = {
        "fill": fill,
        "fill-specializations": [{"appearance": "dark", "value": dark_fill}],
        "groups": [{"layers": glayers[::-1], "shadow": {"kind": "neutral", "opacity": 0.5},
                    "translucency": {"enabled": False, "value": 0.5}}],
        "supported-platforms": {"squares": ["macOS"]},
    }
    with open(os.path.join(d, "icon.json"), "w") as f:
        json.dump(icon, f, indent=2)
        f.write("\n")


def grad(a, b):
    return {"linear-gradient": [f"srgb:{a}", f"srgb:{b}"], "orientation": {"start": {"x": 0.5, "y": 0}, "stop": {"x": 0.5, "y": 1}}}


def rgb(h):
    return ",".join(f"{int(h[i:i+2], 16)/255:.5f}" for i in (0, 2, 4)) + ",1.00000"


write_icon("Lestuds.icon", grad(rgb("F2F6FC"), rgb("D8E3F4")), grad(rgb("34373F"), rgb("121317")),
           [("desk.svg", desk_layer("lestuds-stable.svg"))])
write_icon("LestudsDev.icon", grad(rgb("41444C"), rgb("16171B")), grad(rgb("34373F"), rgb("121317")),
           [("desk.svg", desk_layer("lestuds-dev.svg")), ("tape.svg", tape_layer())])
print("ok")

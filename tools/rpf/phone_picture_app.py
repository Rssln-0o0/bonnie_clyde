"""Builds the phone change for the Co-op app: tiles of our own open the game's
picture-only app (app_texture_display_only), which shows our picture.

VISE's own tiles (phone_app_add) land on the home screen, but pressing one
opens nothing: the phone script (gamemodes, 947d998bd81f7ac1) asks f_bfc62
for the app's link, and for an id it doesn't know that returns 0. VISE numbers
its tiles 0x4C415001, 0x4C415002, ..., which fall in one leaf of f_bfc62's
search (between 626544054 and 1493973799). That leaf's "unknown app" exit,
`jmp` at code offset 0xbfe03, is pointed at the picture app's case (0xbff43,
link 0x764C2EEE) instead: a byte patch of two bytes (vicerpf `.patch.json`,
guarded by the program's SHA-256). Only ids no app uses reach that exit, so
stock apps are untouched, and every VISE tile opens the one picture app: the
host screen for any number of custom apps.

The picture app's screen has no Back button of its own (a script closes it
when a mission is done with it), so Weather's Back behavior (the CELLPHONE
EXIT script event) is copied onto it. Its image is bound to fields a script
fills (UiTextureDisplayOnly._textureDisplay*); those bindings are dropped for
a fixed TiledTextureId, "gta6coop_screen", the picture the co-op mod uploads
through VISE (filed under the name64 of its name). That screen grows, so the
archive is rebuilt and its signature no longer holds: the game takes it only
through vicerpf's mod loader (vicerpf_mods.dll), which turns the check off.

The result is a vicerpf mod, "gta6coop-phone", installed into VODKA's mods
folder with `vicerpf mod install`. The game's files are not touched.

Without --picture, the picture app's screen becomes the Co-op app's native
screen instead: Settings' main screen made into the Co-op menu (fixed text,
our own row events, bound to no object). --list makes it Settings' Wallpaper
screen instead, reading the UiSettingsApp object the mod registers while the
Co-op app is open.

  python phone_picture_app.py [--picture | --list] <game folder> <vicerpf.exe> <work folder> [<VODKA mods folder>]
"""
import subprocess
import sys
from pathlib import Path

import rbf

ARCHIVE = "data/ui/ui_content.rpf"
PICTURE_SCREEN = "phone/app_texture_display_only/screens/app_texture_display_only_main.zmt"
WEATHER_SCREEN = "phone/app_weather/screens/app_weather_main.zmt"
WALLPAPER_SCREEN = "phone/app_settings/screens/app_settings_wallpaper.zmt"
SETTINGS_MAIN_SCREEN = "phone/app_settings/screens/app_settings_main.zmt"
# The apps' flows: each loads what its screens use (its "resource loader").
PICTURE_FLOW = "phone/app_texture_display_only/flow/app_texture_display_only.zmt"
# phone/phone_launcher.zmt, as the archive lists it: by its name64.
LAUNCHER = "9645f8a2a96c09f2.zmt"
SETTINGS_FLOW = "phone/app_settings/flow/app_settings.zmt"
# The object the Co-op screen reads. Bindings find fields by the class's own
# reflection, so a name the game doesn't know ("UiCoopApp") binds nothing
# (Test 54): the screen keeps UiSettingsApp, and the mod registers an object
# of that class under that name while the Co-op app is open.
COOP_OBJECT = "UiSettingsApp"
PICTURE = "app_texture_display_only"


def run(*args):
    r = subprocess.run([str(a) for a in args], capture_output=True, text=True)
    if r.returncode != 0:
        raise SystemExit(f"{args[1]} failed: {r.stderr.strip() or r.stdout.strip()}")
    return r.stdout


# The phone script and the jump patched in it (see the top).
SCRIPT = "pack/story000/story000_script.rpf/6f50e302767e8a04.rpf/947d998bd81f7ac1.zscript"
SCRIPT_SHA256 = "ece274f74d3cdec22d66b61661f7b91d41b5149b18b7354c52a9b04b04557f58"
# The jump's i32 at file offset 0xbff85 (code at 0x180, the jmp at 0xbfe03,
# its operand 2 bytes in), coded as the file stores it: 0x294 (to 0xc0099,
# "no app") becomes 0x13e (to 0xbff43, the picture app).
# The press handler (around 0x1d720d) first checks that the focused app is
# one the player has (the set at this+0xa8) and returns if not: VISE's ids
# never are. The `ret` at code offset 0x1d72ad (file 0x1d742d) becomes a
# `nop` (opcode 0, two zero bytes), so an app outside that set goes on to be
# opened. Its tile has to be on the phone for it to have focus, so in play
# that is only a VISE tile.
SCRIPT_PATCHES = [
    {"offset": 0xBFF85, "find": "e1 5e a7 b6", "replace": "f3 f1 a7 b6"},
    {"offset": 0x1D742D, "find": "50 62", "replace": "00 00"},
]


def add_back(picture_root, weather_root):
    """Copies Weather's screen behaviors (its Back hotkey) onto the picture
    app's screen, after its LayoutParams, as Weather has them."""
    if picture_root.find("BehaviorSet") is not None:
        raise SystemExit("the picture app's screen already has behaviors")
    behaviors = weather_root.find("BehaviorSet")
    if behaviors is None or "EXIT" not in [t.text for t in behaviors.iter("rbf-text")]:
        raise SystemExit("Weather's screen has no Back behavior to copy")
    layout = list(picture_root).index(picture_root.find("LayoutParams"))
    picture_root.insert(layout + 1, behaviors)


SCREEN_PICTURE = "gta6coop_screen"



def show_our_picture(picture_root):
    """Drops the image's script bindings and names our picture as its fixed
    TiledTextureId, the way Weather's background images name theirs."""
    import xml.etree.ElementTree as ET
    images = [i for i in picture_root.iter("Item") if i.get("type") == "UIImage"]
    if len(images) != 1:
        raise SystemExit(f"expected one image on the picture app's screen, found {len(images)}")
    image = images[0]
    bindings = image.find("BindingSet")
    if bindings is None:
        raise SystemExit("the picture app's image has no bindings")
    image.remove(bindings)
    tiled = ET.SubElement(image, "TiledTextureId")
    ET.SubElement(tiled, "rbf-text").text = SCREEN_PICTURE


def coop_list_screen(wallpaper_root):
    """The Co-op app's native screen: Settings' Wallpaper screen (a grid of
    picture cards, a footer line, Back = CELLPHONE EXIT like Weather's),
    reading the mod's object instead of the Settings app's."""
    if COOP_OBJECT == "UiSettingsApp":
        return sum(1 for t in wallpaper_root.iter("rbf-text") if t.text and t.text.startswith("UiSettingsApp."))
    renamed = 0
    for t in wallpaper_root.iter("rbf-text"):
        if t.text and t.text.startswith("UiSettingsApp."):
            t.text = COOP_OBJECT + t.text[len("UiSettingsApp"):]
            renamed += 1
    if renamed == 0:
        raise SystemExit("the Wallpaper screen binds nothing of UiSettingsApp")
    return renamed


# The Co-op menu, written into Settings' main screen (Test 65): its header
# (picture, name, a line under it), two option rows, a section header and two
# more rows. Each row's text is fixed raw text, as the dial pad's keys are
# (`<RawText>1</RawText>`), and selecting it sends CELLPHONE with its own
# event, as Settings' rows send WALLPAPER or RINGTONE.
# The header's name, and the label of its status line under it. Labels are
# served by the mod through VISE (`text_set`, phone.rs MENU_LABELS): the
# game hashes the name when it loads the screen and asks for the words when
# it builds it, so the menu shows the session as it is each time it opens.
MENU_HEADER = ("Co-op", "GTA6COOP_STATUS")
MENU_SECTION = "Players"
MENU_ROWS = {
    # Settings' row: (our label, our event)
    "PRE_Wallpaper_Option": ("GTA6COOP_HOST", "COOP_HOST"),
    "PRE_Ringtone_Option": ("GTA6COOP_JOIN", "COOP_JOIN"),
    "PRE_Plugin_Scanner": ("GTA6COOP_PLAYERS", "COOP_PLAYER_1"),
    "PRE_Plugin_Cloner": ("GTA6COOP_INVITE", "COOP_INVITE"),
}


def text_child(parent, tag, value):
    import xml.etree.ElementTree as ET
    e = ET.SubElement(parent, tag)
    ET.SubElement(e, "rbf-text").text = value
    return e


def set_raw_text(text_item, value):
    """A UIText showing fixed raw text: its label (`Text`) dropped."""
    for old in text_item.findall("Text") + text_item.findall("RawText"):
        text_item.remove(old)
    text_child(text_item, "RawText", value)


def set_label(text_item, label):
    """A UIText showing a text label (`Text`): words the mod serves."""
    for old in text_item.findall("Text") + text_item.findall("RawText"):
        text_item.remove(old)
    text_child(text_item, "Text", label)


def named(root, name):
    found = [i for i in root.iter() if i.find("Name") is not None and ET_text(i.find("Name")) == name]
    if len(found) != 1:
        raise SystemExit(f"expected one {name} on Settings' main screen, found {len(found)}")
    return found[0]


def coop_menu_screen(root):
    """Settings' main screen as the Co-op menu: every binding to the Settings
    object goes (so it needs no object at all), and its texts and row events
    become ours. A part whose visibility came from the object is shown or
    hidden as the menu wants it: rows and the section header show; lock
    icons, "installing" spinners and notification badges don't."""
    import xml.etree.ElementTree as ET
    dropped = 0
    for item in list(root.iter()):
        bs = item.find("BindingSet")
        if bs is None:
            continue
        requests = bs.find("LinkRequests")
        for req in list(requests):
            setup = req.find("BindingSetup")
            path = ET_text(setup.find("Path")) if setup is not None and setup.find("Path") is not None else ""
            if not (path.startswith("_") or path.startswith("UiSettingsApp")):
                continue
            member = ET_text(req.find("MemberPath").find("Path"))
            inverted = any(c.get("type") == "rage__fwuiBoolValueConversion" for c in req.iter("Converter")) and \
                any(i.tag == "Invert" and i.get("rbf-kind") == "0x2000" for i in req.iter())
            if member == "Visible":
                shown = ("Visible" in path or "Section" in path) and "Notification" not in path and not inverted
                for old in item.findall("Visible"):
                    item.remove(old)
                if not shown:
                    ET.SubElement(item, "Visible", {"rbf-kind": "0x3000"})
            requests.remove(req)
            dropped += 1
        if len(requests) == 0:
            item.remove(bs)
    # The screen's binding context, the Settings object, isn't needed now.
    for behaviors in root.iter("Behaviors"):
        for b in list(behaviors):
            if b.get("type") == "rage__fwuiBindingContextBehavior":
                behaviors.remove(b)
    left = [t.text for t in root.iter("rbf-text") if t.text and (t.text.startswith("_") or "UiSettingsApp" in t.text)]
    if left:
        raise SystemExit(f"Settings' main screen still binds {left}")
    set_raw_text(named(root, "TXT_Name"), MENU_HEADER[0])
    set_label(named(root, "TXT_OS"), MENU_HEADER[1])
    picture = named(root, "IMG_Profile_Picture")
    for old in picture.findall("TiledTextureId"):
        picture.remove(old)
    text_child(picture, "TiledTextureId", SCREEN_PICTURE)
    set_raw_text(named(root, "TXT_Header_Plugin"), MENU_SECTION)
    for row_name, (text, event) in MENU_ROWS.items():
        row = named(root, row_name)
        texts = [i for i in row.iter("Item") if i.get("type") == "UIText"]
        if len(texts) != 1:
            raise SystemExit(f"expected one text in {row_name}, found {len(texts)}")
        set_label(texts[0], text)
        # The row's select event; the Settings row is the panel whose Name
        # this is, with its behaviors beside the name.
        ops = [o for o in row.iter("ScriptEventOp")]
        if len(ops) != 1:
            raise SystemExit(f"expected one event in {row_name}, found {len(ops)}")
        hp = ops[0].find("HashParameter")
        hp.find("rbf-text").text = event
    return dropped


def load_settings_parts(picture_flow, settings_flow):
    """Adds what Settings loads for its screens' parts (the card templates,
    their textures, its feedback context) to the picture app's resource
    loader: without them the Co-op screen's grid has no template to build
    tiles from and stays empty (Tests 53-59). Settings' own screens aren't
    added: the Co-op app has one screen of its own."""
    def resources(root):
        found = [r for r in root.iter("Resources")]
        if len(found) != 1:
            raise SystemExit(f"expected one resource list in a flow, found {len(found)}")
        return found[0]
    ours, theirs = resources(picture_flow), resources(settings_flow)
    have = {ET_text(i) for i in ours}
    added = 0
    for item in theirs:
        if item.get("type") == "UIObjectSceneStreamingDependencyResource" or ET_text(item) in have:
            continue
        ours.append(item)
        added += 1
    if added == 0:
        raise SystemExit("Settings' flow loads nothing to add")
    return added


def launcher_exit(launcher):
    """Gives the launcher's picture-app state the link every other app's
    state has: `exit_app` back up (`^`) to the home screen. Without it the
    app's Back leaves the launcher in that state, so asking for the app
    again changes nothing until the phone is put away (Tests 63-76). The
    link is copied from Weather's state."""
    def state(name):
        found = [i for i in launcher.iter("Item")
                 if i.find("ID/rbf-text") is not None and i.find("ID/rbf-text").text == name
                 and i.find("State") is not None]
        if len(found) != 1:
            raise SystemExit(f"expected one launcher state {name}, found {len(found)}")
        return found[0]
    ours, weather = state("app_texture_display_only"), state("app_weather")
    if ours.find("LinkMap") is not None:
        raise SystemExit("the launcher's picture-app state has a LinkMap already")
    links = weather.find("LinkMap")
    if links is None or [i.get("key") for i in links] != ["exit_app"]:
        raise SystemExit("Weather's launcher state doesn't hold just an exit_app link")
    import copy
    ours.append(copy.deepcopy(links))


def ET_text(item):
    return " ".join(t.text or "" for t in item.iter("rbf-text"))


def extract_one(vicerpf, archive, exe, entry, out):
    run(vicerpf, "extract", archive, "--exe", exe, "-p", "*" + entry, "-o", out)
    found = [f for f in out.rglob("*.zmt") if f.as_posix().endswith(entry)]
    if len(found) != 1:
        raise SystemExit(f"expected one {entry}, found {len(found)}")
    return found[0]


def main(argv):
    # --picture: the earlier screen (our one picture) instead of the list.
    picture_only = "--picture" in argv
    # --list: Settings' Wallpaper grid reading the mod's object (Test 60).
    wallpaper_list = "--list" in argv
    argv = [a for a in argv if a not in ("--picture", "--list")]
    if len(argv) not in (3, 4):
        print(__doc__)
        return 2
    game, vicerpf, work = Path(argv[0]), Path(argv[1]), Path(argv[2])
    exe = game / "game_scarlett_master.exe"
    work.mkdir(parents=True, exist_ok=True)
    # The archive itself, then the launcher out of it.
    run(vicerpf, "extract", game / "data.rpf", "-p", "*ui_content.rpf", "-o", work / "archive")
    archive = work / "archive" / "data.rpf" / ARCHIVE
    # A vicerpf mod, as loose files. Weather keeps its own state now.
    mod = work / "mod"
    if mod.exists():
        import shutil
        shutil.rmtree(mod)
    patch = mod / (SCRIPT + ".patch.json")
    patch.parent.mkdir(parents=True, exist_ok=True)
    import json
    patch.write_text(json.dumps({"sha256": SCRIPT_SHA256, "patches": SCRIPT_PATCHES}, indent=2))
    # The picture app's screen, with Weather's Back behavior.
    pv, picture = rbf.load(extract_one(vicerpf, archive, exe, PICTURE_SCREEN, work / "screens"))
    _, weather = rbf.load(extract_one(vicerpf, archive, exe, WEATHER_SCREEN, work / "screens"))
    if picture_only:
        px = rbf.to_xml(picture)
        add_back(px, rbf.to_xml(weather))
        show_our_picture(px)
        what = f"shows {SCREEN_PICTURE}"
    else:
        if wallpaper_list:
            _, wallpaper = rbf.load(extract_one(vicerpf, archive, exe, WALLPAPER_SCREEN, work / "screens"))
            px = rbf.to_xml(wallpaper)
            n = coop_list_screen(px)
            shows = f"the Wallpaper grid reading {COOP_OBJECT} ({n} bindings)"
        else:
            _, main_screen = rbf.load(extract_one(vicerpf, archive, exe, SETTINGS_MAIN_SCREEN, work / "screens"))
            px = rbf.to_xml(main_screen)
            n = coop_menu_screen(px)
            shows = f"the Co-op menu ({len(MENU_ROWS)} rows, {n} of Settings' bindings dropped)"
        fv, flow = rbf.load(extract_one(vicerpf, archive, exe, PICTURE_FLOW, work / "flows"))
        _, settings_flow = rbf.load(extract_one(vicerpf, archive, exe, SETTINGS_FLOW, work / "flows"))
        fx = rbf.to_xml(flow)
        added = load_settings_parts(fx, rbf.to_xml(settings_flow))
        flow_out = mod / "data.rpf" / ARCHIVE / PICTURE_FLOW
        flow_out.parent.mkdir(parents=True, exist_ok=True)
        flow_out.write_bytes(rbf.dump(fv, rbf.from_xml(fx)))
        what = f"shows {shows}, loading {added} of Settings' parts"
    screen = mod / "data.rpf" / ARCHIVE / PICTURE_SCREEN
    screen.parent.mkdir(parents=True, exist_ok=True)
    screen.write_bytes(rbf.dump(pv, rbf.from_xml(px)))
    lv, launcher = rbf.load(extract_one(vicerpf, archive, exe, LAUNCHER, work / "launcher"))
    lx = rbf.to_xml(launcher)
    launcher_exit(lx)
    launcher_out = mod / "data.rpf" / ARCHIVE / LAUNCHER
    launcher_out.write_bytes(rbf.dump(lv, rbf.from_xml(lx)))
    run(vicerpf, "mod", "init", mod, "--name", "gta6coop-phone", "--game", game)
    print(f"built {mod}: VISE's tiles open {PICTURE}, which has a Back button and {what}")
    if len(argv) == 4:
        said = run(vicerpf, "mod", "install", game, mod, "--mods", argv[3])
        print(said.strip())
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))

# dmgbuild settings for the GSpot dmg window. Used on a CI runner only, by
# scripts/dmg-layout/make.sh, to make src-tauri/dmg/DS_Store and src-tauri/dmg/background.tiff.
# dmgbuild writes the .DS_Store itself (no Finder, no AppleScript).
#   dmgbuild -s settings.py -D app=<GSpot.app> -D background=<background.png> GSpot out.dmg
# The volume name must stay "GSpot": the .DS_Store finds the background through the volume name.
# Icon places are the centres of the icons, in points from the top left of the window.
# scripts/dmg-layout/background.swift draws the arrow between them.

app = defines["app"]  # noqa: F821 (dmgbuild puts `defines` in this file's namespace)
background = defines["background"]  # noqa: F821; background@2x.png next to it is used too

format = "UDZO"
filesystem = "APFS"  # the file system of the release dmg (hdiutil create's default)
files = [app]
symlinks = {"Applications": "/Applications"}

window_rect = ((200, 140), (600, 400))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
show_icon_preview = False
include_icon_view_settings = True
include_list_view_settings = False
arrange_by = None
label_pos = "bottom"
text_size = 13
icon_size = 128
icon_locations = {
    "GSpot.app": (150, 190),
    "Applications": (450, 190),
}

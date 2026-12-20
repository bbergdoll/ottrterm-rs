# dmgbuild settings for the OttrTerm disk image; scripts/dmg-macos.sh passes these
# with -D: app (the .app to package), background (a two-resolution .tiff) and icon
# (the volume icon, an .icns).
#
# The icon positions match the plates and arrow drawn in assets/dmg/background.svg.
import os.path

app = defines["app"]  # noqa: F821, dmgbuild provides `defines`
app_name = os.path.basename(app)

# UDZO (zlib) opens on every macOS the app supports (11 and later).
format = "UDZO"
filesystem = "HFS+"
size = None

files = [app]
symlinks = {"Applications": "/Applications"}
hide_extensions = [app_name]

icon = defines["icon"]  # noqa: F821
background = defines["background"]  # noqa: F821

# Finder's window size includes its 32-point title bar, so this leaves 640x400 for
# the background.
window_rect = ((200, 140), (640, 432))
default_view = "icon-view"
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
include_icon_view_settings = True

icon_size = 128
text_size = 13
arrange_by = None
icon_locations = {
    app_name: (160, 190),
    "Applications": (480, 190),
}

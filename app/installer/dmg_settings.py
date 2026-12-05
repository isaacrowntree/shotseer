# dmgbuild settings for Shotseer's drag-to-Applications disk image (cargo xtask package, on macOS).
import os.path
app = defines["app"]
format = "ULFO"                      # LZFSE: small, fast, macOS 10.11+
filesystem = "APFS"
files = [app]
symlinks = {"Applications": "/Applications"}
background = defines["background"]   # 640×400 (@2x inside the TIFF-less PNG pair is fine)
window_rect = ((200, 120), (640, 400))
icon_size = 112
text_size = 13
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
default_view = "icon-view"
icon_locations = {os.path.basename(app): (176, 196), "Applications": (464, 196)}

"""Open in Scute, at a right click on a folder or in one, in GNOME's Files. Needs nautilus-python; without it nothing
reads this file."""
from gi.repository import Gio, GObject, Nautilus

APP = "cc.skink.Scute"


class ScuteFolderMenu(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, files):
        return self.items("on", files[0]) if len(files) == 1 and files[0].is_directory() else []

    def get_background_items(self, folder):
        return self.items("in", folder)

    def items(self, where, folder):
        place = folder.get_location()
        # A folder with no path (the bin, a phone) is none a shell can start in.
        if not place.get_path():
            return []
        item = Nautilus.MenuItem(name=f"Scute::{where}", label="Open in Scute", icon=APP)
        item.connect("activate", lambda _: Gio.DesktopAppInfo.new(f"{APP}.desktop").launch([place], None))
        return [item]

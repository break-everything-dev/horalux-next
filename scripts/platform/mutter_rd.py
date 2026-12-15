# Pointer input for headless Mutter through org.gnome.Mutter.RemoteDesktop,
# from ONE D-Bus connection (a session belongs to the connection that created
# it). Adapted from Sonolux (MIT). Run with a Python that has PyGObject.
#
# Usage: python3 mutter_rd.py click:X,Y [click:X,Y ...] [sleep:SECONDS]
import sys
import time

from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION, None)


def call(path, iface, method, args=None, out=None):
    return bus.call_sync('org.gnome.Mutter.RemoteDesktop', path, iface, method, args,
                         GLib.VariantType(out) if out else None, Gio.DBusCallFlags.NONE, -1, None)


sp = call('/org/gnome/Mutter/RemoteDesktop', 'org.gnome.Mutter.RemoteDesktop', 'CreateSession', None, '(o)')[0]
S = 'org.gnome.Mutter.RemoteDesktop.Session'
call(sp, S, 'Start')
time.sleep(0.5)
# Park the pointer in the top-left corner, then move relatively.
call(sp, S, 'NotifyPointerMotionRelative', GLib.Variant('(dd)', (-5000.0, -5000.0)))
time.sleep(0.2)
pos = [0, 0]


def move(x, y):
    call(sp, S, 'NotifyPointerMotionRelative', GLib.Variant('(dd)', (float(x - pos[0]), float(y - pos[1]))))
    pos[:] = [x, y]
    time.sleep(0.2)


for cmd in sys.argv[1:]:
    kind, _, arg = cmd.partition(':')
    if kind == 'click':
        move(*map(int, arg.split(',')))
        call(sp, S, 'NotifyPointerButton', GLib.Variant('(ib)', (272, True)))
        call(sp, S, 'NotifyPointerButton', GLib.Variant('(ib)', (272, False)))
        time.sleep(0.4)
    elif kind == 'sleep':
        time.sleep(float(arg))
call(sp, S, 'Stop')

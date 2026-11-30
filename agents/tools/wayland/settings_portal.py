#!/usr/bin/env python3
"""Minimal appearance portal for a private headless test bus, never the user bus."""
import os
from pathlib import Path
import sys
from gi.repository import Gio, GLib

state_file, ready_file = map(Path, sys.argv[1:])
if str(state_file.parent) not in os.environ.get('DBUS_SESSION_BUS_ADDRESS', ''):
    raise SystemExit('The settings stub requires its private test bus')

interface = 'org.freedesktop.portal.Settings'
object_path = '/org/freedesktop/portal/desktop'
xml = '''<node><interface name="org.freedesktop.portal.Settings">
<property name="version" type="u" access="read"/>
<method name="Read"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<method name="ReadOne"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<signal name="SettingChanged"><arg type="s"/><arg type="s"/><arg type="v"/></signal>
</interface></node>'''


def scheme():
    return 1 if state_file.read_text().strip() == 'dark' else 2


current = scheme()
connection = Gio.bus_get_sync(Gio.BusType.SESSION, None)


def method(conn, sender, path, iface, name, parameters, invocation):
    namespace, key = parameters.unpack()
    if namespace == 'org.freedesktop.appearance' and key == 'color-scheme':
        invocation.return_value(GLib.Variant('(v)', (GLib.Variant('u', current),)))
    else:
        invocation.return_dbus_error('org.freedesktop.portal.Error.NotFound', 'No test setting')


connection.register_object(object_path, Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0], method,
                           lambda *_: GLib.Variant('u', 2), None)
owner = Gio.bus_own_name_on_connection(connection, 'org.freedesktop.portal.Desktop',
    Gio.BusNameOwnerFlags.NONE, lambda *_: ready_file.touch(), lambda *_: sys.exit(1))


def changed():
    global current
    latest = scheme()
    if latest != current:
        current = latest
        connection.emit_signal(None, object_path, interface, 'SettingChanged',
            GLib.Variant('(ssv)', ('org.freedesktop.appearance', 'color-scheme', GLib.Variant('u', current))))
    return True


GLib.timeout_add(100, changed)
GLib.MainLoop().run()

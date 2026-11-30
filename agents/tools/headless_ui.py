#!/usr/bin/env python3
"""Capture Kirin in an isolated headless Sway session, never on the user's desktop.

Requires sway, swaymsg, and grim. Explicit paths allow an unpacked toolchain.
Example: python3 agents/tools/headless_ui.py --app target/debug/kirin --output target/ui.png
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import shlex
import sys
import subprocess
import tempfile
import time


def wait_for(predicate, processes, timeout=20):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if any(process.poll() is not None for process in processes):
            raise RuntimeError("A UI process exited; inspect the compositor and app logs")
        result = predicate()
        if result:
            return result
        time.sleep(0.1)
    raise TimeoutError("Headless UI did not become ready")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--app', default='target/debug/kirin')
    parser.add_argument('--binary', type=Path)
    parser.add_argument('--capture-opening', action='store_true', help='Capture opening progress or failure without waiting for analysis success')
    parser.add_argument('--client-decorations', action='store_true', help='Let the app draw its window frame')
    parser.add_argument('--floating', action='store_true', help='Float windows to inspect client-side corners and shadows')
    parser.add_argument('--empty', action='store_true', help='Start without the sample program')
    parser.add_argument('--appearance', choices=['light', 'dark'])
    parser.add_argument('--appearance-after', choices=['light', 'dark'])
    parser.add_argument('--size', nargs=2, type=int, default=[1440, 1000], metavar=('WIDTH', 'HEIGHT'))
    parser.add_argument('--sway', default=shutil.which('sway'))
    parser.add_argument('--swaymsg', default=shutil.which('swaymsg'))
    parser.add_argument('--wtype', default=shutil.which('wtype'))
    parser.add_argument('--type', dest='text')
    parser.add_argument('--key', action='append', default=[])
    parser.add_argument('--after-shortcut', action='append', default=[], help='Shortcut after text and key input')
    parser.add_argument('--capture-clipboard', action='store_true', help='Save the private compositor clipboard after interaction')
    parser.add_argument('--quit-after-capture', action='store_true')
    parser.add_argument('--interaction-delay', type=float, default=0., help='Wait for asynchronous restored content before input')
    parser.add_argument('--settle-seconds', type=float, default=0., help='Additional wait for asynchronous UI work before capture')
    parser.add_argument('--shortcut', action='append', default=[])
    parser.add_argument('--grim', default=shutil.which('grim'))
    parser.add_argument('--output', type=Path, default=Path('target/ui/sample.png'))
    parser.add_argument('--restore-session', type=Path)
    parser.add_argument('--resize-after', nargs=2, type=int, action='append', default=[], metavar=('WIDTH', 'HEIGHT'))
    parser.add_argument('--window-size', nargs=2, type=int, metavar=('WIDTH', 'HEIGHT'), help='Resize the focused floating window after interactions')
    parser.add_argument('--scroll-after-drag', nargs=3, type=int, action='append', default=[], metavar=('X', 'Y', 'DELTA'))
    parser.add_argument('--double-click', nargs=2, type=int, action='append', default=[], metavar=('X', 'Y'))
    parser.add_argument('--right-click', nargs=2, type=int, action='append', default=[], metavar=('X', 'Y'))
    parser.add_argument('--after-drag', nargs=4, type=int, action='append', default=[], metavar=('FROM_X', 'FROM_Y', 'TO_X', 'TO_Y'))
    parser.add_argument('--drag', nargs=4, type=int, action='append', default=[], metavar=('FROM_X', 'FROM_Y', 'TO_X', 'TO_Y'))
    parser.add_argument('--scroll', nargs=3, type=int, action='append', default=[], metavar=('X', 'Y', 'DELTA'))
    parser.add_argument('--after-menu-delay', type=float, default=0., help='Wait after opening a context menu for asynchronous items')
    parser.add_argument('--after-right-click', nargs=2, type=int, action='append', default=[], metavar=('X', 'Y'))
    parser.add_argument('--after-click', nargs=2, type=int, action='append', default=[], metavar=('X', 'Y'))
    parser.add_argument('--ctrl-hover', nargs=2, type=int, metavar=('X', 'Y'), help='Capture .hover.png with Control held, then capture after release')
    parser.add_argument('--ctrl-click', nargs=2, type=int, action='append', default=[], metavar=('X', 'Y'))
    parser.add_argument('--click', nargs=2, type=int, action='append', default=[], metavar=('X', 'Y'))
    args = parser.parse_args()
    if args.appearance_after and not args.appearance:
        parser.error("appearance-after requires an initial appearance")
    if any(value < 320 or value > 8192 for size in [args.size, *args.resize_after] for value in size):
        parser.error("size must be between 320 and 8192 pixels per dimension")
    for tool in ('sway', 'swaymsg', 'grim'):
        if not getattr(args, tool):
            parser.error(f'{tool} is required')
    if (args.text is not None or args.key or args.shortcut or args.after_shortcut or args.quit_after_capture or args.ctrl_click or args.ctrl_hover) and not args.wtype:
        parser.error('wtype is required for keyboard input')
    args.output = args.output.resolve()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix='kirin-headless-') as directory:
        root = Path(directory)
        runtime = root / 'runtime'
        runtime.mkdir(mode=0o700)
        config = root / 'sway.conf'
        border = 'csd' if args.client_decorations or args.floating else 'none'
        cursor_timeout = 0 if args.ctrl_hover else 100
        config.write_text(f'xwayland disable\noutput HEADLESS-1 resolution {args.size[0]}x{args.size[1]}\nseat * hide_cursor {cursor_timeout}\nfor_window [app_id=".*"] border {border}\n')
        env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime), WLR_BACKENDS='headless', WLR_RENDERER='pixman', XDG_STATE_HOME=str(root / 'state'), XDG_CONFIG_HOME=str(args.output.parent / 'config'), XDG_CACHE_HOME=str(args.output.parent / 'cache'), XDG_DATA_HOME=str(args.output.parent / 'data'))
        env.pop('DISPLAY', None)
        env.pop('WAYLAND_DISPLAY', None)
        processes = []
        try:
            if args.appearance:
                address_file = root / 'bus.address'
                with address_file.open('w') as address_output:
                    bus = subprocess.Popen(['dbus-daemon', '--session', '--nofork', '--print-address=1', f'--address=unix:path={root / "bus"}'], stdout=address_output, stderr=subprocess.DEVNULL)
                processes.append(bus)
                env['DBUS_SESSION_BUS_ADDRESS'] = wait_for(lambda: address_file.read_text().strip(), processes)
                appearance_file = root / 'appearance'
                appearance_file.write_text(args.appearance)
                ready_file = root / 'portal.ready'
                portal = subprocess.Popen([sys.executable, str(Path(__file__).resolve().parent / 'wayland/settings_portal.py'), str(appearance_file), str(ready_file)], env=env)
                processes.append(portal)
                wait_for(ready_file.exists, processes)
            with args.output.with_suffix('.compositor.log').open('w') as compositor_log, args.output.with_suffix('.app.log').open('w') as app_log:
                compositor = subprocess.Popen([args.sway, '--unsupported-gpu', '--config', str(config)], env=env, stdout=compositor_log, stderr=subprocess.STDOUT)
                processes.append(compositor)
                socket = wait_for(lambda: next(runtime.glob('wayland-[0-9]'), None), processes)
                ipc = wait_for(lambda: next(runtime.glob('sway-ipc.*.sock'), None), processes)
                if args.floating:
                    subprocess.run([args.swaymsg, '-s', str(ipc), 'for_window [all] floating enable'], env=env, check=True, stdout=subprocess.DEVNULL)
                env['WAYLAND_DISPLAY'] = socket.name
                if args.restore_session:
                    state_file = root / 'state/kirin/workspace.json'
                    state_file.parent.mkdir(parents=True)
                    shutil.copyfile(args.restore_session, state_file)
                app = subprocess.Popen([str(Path(args.app).resolve()), *([str(args.binary.resolve())] if args.binary else [] if args.empty else ['--sample'])], env=env, stdout=app_log, stderr=subprocess.STDOUT)
                processes.append(app)

                def tree_has_window():
                    result = subprocess.run([args.swaymsg, '-s', str(ipc), '-t', 'get_tree'], env=env, capture_output=True, text=True, check=True)
                    def contains(node):
                        return node.get('pid') == app.pid or any(contains(child) for child in node.get('nodes', []) + node.get('floating_nodes', []))
                    return contains(json.loads(result.stdout))

                wait_for(tree_has_window, processes)
                if args.binary and not args.capture_opening:
                    def analysis_ready():
                        try:
                            data = json.loads((root / 'state/kirin/workspace.json').read_text())
                        except (OSError, json.JSONDecodeError):
                            return False
                        def loaded(node):
                            if isinstance(node, dict):
                                if node.get('panel_name') == 'kirin.program':
                                    return node.get('info', {}).get('panel', {}).get('image', '').startswith('sha256:')
                                return any(loaded(value) for value in node.values())
                            return isinstance(node, list) and any(loaded(value) for value in node)
                        return loaded(data)
                    wait_for(analysis_ready, processes, timeout=120)
                # Allow first-frame layout and font upload after the window maps.
                time.sleep(0.5 + max(0., min(args.interaction_delay, 60.)))
                if args.ctrl_hover or args.ctrl_click or args.scroll_after_drag or args.double_click or args.click or args.scroll or args.drag or args.right_click or args.after_click or args.after_drag or args.after_right_click:
                    protocol = Path(__file__).resolve().parent / 'wayland/wlr-virtual-pointer-unstable-v1.xml'
                    subprocess.run(['wayland-scanner', 'client-header', str(protocol), str(root / 'virtual-pointer.h')], check=True)
                    subprocess.run(['wayland-scanner', 'private-code', str(protocol), str(root / 'virtual-pointer.c')], check=True)
                    flags = shlex.split(subprocess.check_output(['pkg-config', '--cflags', '--libs', 'wayland-client'], text=True))
                    subprocess.run(['cc', '-Wall', '-Wextra', '-Werror', '-I', str(root), str(protocol.parent / 'click.c'), str(root / 'virtual-pointer.c'), '-o', str(root / 'click'), *flags], check=True)
                    if args.scroll_after_drag or args.double_click or args.click or args.scroll or args.drag or args.right_click:
                        subprocess.run([str(root / 'click'), '--size', *map(str, args.size), *[str(coordinate) for click in args.click for coordinate in click], *[item for scroll in args.scroll for item in ['--scroll', *map(str, scroll)]], *[item for drag in args.drag for item in ['--drag', *map(str, drag)]], *[item for scroll in args.scroll_after_drag for item in ['--scroll', *map(str, scroll)]], *[item for click in args.double_click for item in ['--double-click', *map(str, click)]], *[item for click in args.right_click for item in ['--right-click', *map(str, click)]]], env=env, check=True)
                    time.sleep(0.3)
                for click in args.ctrl_click:
                    # Keep the virtual keyboard alive while the virtual pointer
                    # sends its press, then release Control before later input.
                    with subprocess.Popen([args.wtype, '-M', 'ctrl', '-s', '1000', '-m', 'ctrl'], env=env) as keyboard:
                        time.sleep(0.2)
                        subprocess.run([str(root / 'click'), '--size', *map(str, args.size), *map(str, click)], env=env, check=True)
                        if keyboard.wait(timeout=5) != 0:
                            raise RuntimeError('Control-click modifier injection failed')
                    time.sleep(0.5)
                def send_shortcut(shortcut):
                    *modifiers, key = shortcut.split('+')
                    if any(modifier not in ('ctrl', 'shift', 'alt', 'logo') for modifier in modifiers):
                        parser.error('Unsupported shortcut modifier')
                    arguments = [args.wtype, '-s', '300']
                    for modifier in modifiers:
                        arguments.extend(['-M', modifier])
                    arguments.extend(['-k', key])
                    for modifier in reversed(modifiers):
                        arguments.extend(['-m', modifier])
                    subprocess.run(arguments, env=env, check=True)
                    time.sleep(0.5)
                for shortcut in args.shortcut:
                    send_shortcut(shortcut)
                if args.text is not None:
                    subprocess.run([args.wtype, '-s', '300', '-d', '50', '--', args.text], env=env, check=True)
                    time.sleep(0.5)
                for key in args.key:
                    subprocess.run([args.wtype, '-s', '300', '-k', key], env=env, check=True)
                    time.sleep(0.5)
                for shortcut in args.after_shortcut:
                    send_shortcut(shortcut)
                if args.after_drag:
                    subprocess.run([str(root / 'click'), '--size', *map(str, args.size), *[item for drag in args.after_drag for item in ['--drag', *map(str, drag)]]], env=env, check=True)
                    time.sleep(0.5)
                if args.after_right_click:
                    subprocess.run([str(root / 'click'), '--size', *map(str, args.size), *[item for click in args.after_right_click for item in ['--right-click', *map(str, click)]]], env=env, check=True)
                if args.after_menu_delay:
                    time.sleep(max(0., min(args.after_menu_delay, 10.)))
                if args.after_click:
                    subprocess.run([str(root / 'click'), '--size', *map(str, args.size), *[str(coordinate) for click in args.after_click for coordinate in click]], env=env, check=True)
                    time.sleep(0.5)
                if args.appearance_after:
                    appearance_file.write_text(args.appearance_after)
                    time.sleep(0.5)
                for width, height in args.resize_after:
                    subprocess.run([args.swaymsg, '-s', str(ipc), 'output', 'HEADLESS-1', 'resolution', f'{width}x{height}'], env=env, check=True, stdout=subprocess.DEVNULL)
                    time.sleep(0.5)
                if args.window_size:
                    width, height = args.window_size
                    subprocess.run([args.swaymsg, '-s', str(ipc), '[con_id=__focused__]', 'resize', 'set', 'width', f'{width}px', 'height', f'{height}px'], env=env, check=True, stdout=subprocess.DEVNULL)
                    time.sleep(0.5)
                tree = subprocess.run([args.swaymsg, '-s', str(ipc), '-t', 'get_tree'], env=env, check=True, capture_output=True, text=True)
                args.output.with_suffix('.tree.json').write_text(tree.stdout)
                if args.ctrl_hover:
                    # Move without selecting, then exercise modifier-only feedback
                    # while another pane may still own keyboard focus.
                    pointer_env = dict(env, KIRIN_POINTER_HOLD_MS='3500')
                    with subprocess.Popen([str(root / 'click'), '--size', *map(str, args.size), '--move', *map(str, args.ctrl_hover)], env=pointer_env) as pointer:
                        time.sleep(0.3)
                        with subprocess.Popen([args.wtype, '-M', 'ctrl', '-s', '1500', '-m', 'ctrl'], env=env) as keyboard:
                            time.sleep(0.5)
                            subprocess.run([args.grim, '-c', str(args.output.with_suffix('.hover.png'))], env=env, check=True)
                            if keyboard.wait(timeout=5) != 0:
                                raise RuntimeError('Control-hover modifier injection failed')
                        time.sleep(0.3)
                        subprocess.run([args.grim, '-c', str(args.output.with_suffix('.release.png'))], env=env, check=True)
                        if pointer.wait(timeout=5) != 0:
                            raise RuntimeError('Hover pointer injection failed')
                    time.sleep(0.3)
                time.sleep(max(0., min(args.settle_seconds, 60.)))
                subprocess.run([args.grim, str(args.output)], env=env, check=True)
                if app.poll() is not None:
                    raise RuntimeError('Kirin exited during capture')
                if args.capture_clipboard:
                    clipboard = subprocess.check_output(['wl-paste', '--no-newline'], env=env, timeout=5)
                    args.output.with_suffix('.clipboard.txt').write_bytes(clipboard)
                if args.quit_after_capture:
                    subprocess.run([args.wtype, '-s', '300', '-M', 'ctrl', '-k', 'q', '-m', 'ctrl'], env=env, check=True)
                    if app.wait(timeout=10) != 0:
                        raise RuntimeError('Kirin did not exit cleanly')
                state = root / 'state/kirin/workspace.json'
                if state.exists():
                    shutil.copyfile(state, args.output.with_suffix('.session.json'))
                print(args.output)
        finally:
            for process in reversed(processes):
                if process.poll() is None:
                    process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()


if __name__ == '__main__':
    main()

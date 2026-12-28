#!/usr/bin/python3
"""Run a test command with GNOME Shell, Wayland and dconf isolated from the host session."""

import argparse
from contextlib import contextmanager
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


DISPLAY = "daylight-test"
PROBE = "daylight-probe@example.invalid"


@contextmanager
def background(command, log):
    with subprocess.Popen(command, stdout=log, stderr=subprocess.STDOUT) as process:
        try:
            yield
        finally:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()


def run_in_session(command):
    root = Path(os.environ["DAYLIGHT_PRIVATE_DCONF_ROOT"])
    log_path = root / "shell.log"
    if os.environ.get("DAYLIGHT_OBSERVE_PLAYBACK") == "1":
        subprocess.run(
            ["gsettings", "set", "org.gnome.shell", "enabled-extensions", f"['{PROBE}']"],
            check=True,
        )
        subprocess.run(
            ["gsettings", "set", "org.gnome.shell", "disable-user-extensions", "false"],
            check=True,
        )
    with log_path.open("w") as log, background(
        [
            "gnome-shell", "--headless", "--no-x11", "--virtual-monitor=1280x900",
            f"--wayland-display={DISPLAY}",
        ],
        log,
    ):
        try:
            subprocess.run(
                ["gdbus", "wait", "--session", "--timeout=15", "org.gnome.Shell"],
                check=True,
                timeout=20,
            )
            # Shell is started without a parent display; only the test command
            # receives the address of the display it just opened.
            env = dict(os.environ, WAYLAND_DISPLAY=DISPLAY, GDK_BACKEND="wayland")
            result = subprocess.run(command, env=env, timeout=240)
            if result.returncode:
                print(log_path.read_text(), file=sys.stderr)
            return result.returncode
        except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
            print(log_path.read_text(), file=sys.stderr)
            raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--observe-playback", action="store_true", help="Observe Mutter wallpaper calls")
    parser.add_argument("--data-dir", type=Path, help="Prepend an unpacked DEB's usr/share")
    parser.add_argument("command", nargs=argparse.REMAINDER)
    args = parser.parse_args()
    command = args.command
    if command[:1] == ["--"]:
        command = command[1:]
    if not command:
        parser.error("specify a command after --")

    with tempfile.TemporaryDirectory(prefix="daylight-session-") as directory:
        root = Path(directory)
        env = os.environ.copy()
        for key in (
            "DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS",
            "DBUS_STARTER_ADDRESS", "DBUS_STARTER_BUS_TYPE", "AT_SPI_BUS_ADDRESS",
            "SESSION_MANAGER", "XDG_SESSION_ID", "GSETTINGS_SCHEMA_DIR",
            "PIPEWIRE_REMOTE", "PIPEWIRE_RUNTIME_DIR",
        ):
            env.pop(key, None)
        for key, name in {
            "HOME": "home",
            "XDG_CONFIG_HOME": "config",
            "XDG_CACHE_HOME": "cache",
            "XDG_DATA_HOME": "data",
            "XDG_STATE_HOME": "state",
            "XDG_RUNTIME_DIR": "runtime",
        }.items():
            path = root / name
            path.mkdir(mode=0o700)
            env[key] = str(path)
        profile = root / "dconf-profile"
        profile.write_text("user-db:user\n", encoding="utf-8")
        if args.observe_playback:
            shutil.copytree(
                Path(__file__).with_name("gnome-probe"),
                root / "data" / "gnome-shell" / "extensions" / PROBE,
            )
        data_dirs = "/usr/local/share:/usr/share"
        if args.data_dir:
            data_dirs = f"{args.data_dir.resolve()}:{data_dirs}"
        env.update(
            DAYLIGHT_PRIVATE_DCONF_ROOT=str(root),
            DAYLIGHT_GNOME_PARSER="1",
            DAYLIGHT_OBSERVE_PLAYBACK="1" if args.observe_playback else "0",
            DCONF_PROFILE=str(profile),
            GSETTINGS_BACKEND="dconf",
            LANGUAGE="C",
            LC_ALL="C.UTF-8",
            XDG_CONFIG_DIRS="/etc/xdg",
            XDG_CURRENT_DESKTOP="ubuntu:GNOME",
            XDG_DATA_DIRS=data_dirs,
            XDG_SESSION_TYPE="wayland",
        )
        with (root / "session.log").open("w+") as log:
            try:
                result = subprocess.run(
                    ["dbus-run-session", "--", sys.executable, "-c",
                     "import runpy, sys; sys.exit(runpy.run_path(sys.argv[1])['run_in_session'](sys.argv[2:]))",
                     str(Path(__file__).resolve()), *command],
                    env=env, stderr=log,
                )
            finally:
                # The document portal may leave its test-only FUSE mount behind
                # when the private bus closes before services have finished.
                if unmount := shutil.which("fusermount3"):
                    subprocess.run(
                        [unmount, "-uz", str(root / "runtime/doc")],
                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                        timeout=5,
                    )
            if result.returncode:
                log.seek(0)
                print(log.read(), file=sys.stderr)
            return result.returncode


if __name__ == "__main__":
    sys.exit(main())

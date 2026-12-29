# systemw

A replacement for systemd on Windows: services are declared in Nix, with the module
system and the option names of NixOS, and one command brings the PC to what the
configuration says. It is written in Rust and built by
[nova-nix](https://github.com/Novavero-AI/nova-nix) in its sandbox.

It does not replace Windows' own Service Control Manager (SCM) but builds on it. Every
service is an ordinary Windows service with an account of its own, which `services.msc`
and `sc.exe` show too. What the SCM lacks is added: readiness, timers, a restart
policy, logs, generations and rollback.

| On NixOS | Here |
|---|---|
| `/etc/nixos/configuration.nix` | `C:\ProgramData\systemw\configuration.nix` |
| `nixos-rebuild switch` | `systemw switch` |
| `systemd.services.NAME` | `windows.services.NAME` |
| `systemctl` | `systemctl` |
| `journalctl` | `journalctl` |

## Features

- **Services start by themselves with Windows**, in the order of their dependencies
  and with nobody signed in. Seen on Windows 11 on 2026-12-28: after a restart four
  services were up within 20 seconds of the start of Windows, one of them only once
  the one it requires was ready, and a timer went on.
- **Dependencies:** `requires`, `wants`, `after`, `bindsTo`, also on Windows' own
  services (`"windows:Dnscache"`). A circle is refused before anything changes.
- **Readiness:** a service counts as started once a port is open, a named pipe is
  there, or a program of yours says so. What requires it waits.
- **Kinds:** `simple` programs, `oneshot` jobs, and `native` programs that are Windows
  services already.
- **Timers:** `startAt = "Mon..Fri 09:00"`, as systemd writes them. A run that was
  missed while the PC was off is made up for.
- **Restarts:** `no`, `on-failure` or `always`. After five ends within a minute a
  service is given up.
- **Generations and rollback:** where a service does not become ready, or the switch is
  cut off, the PC goes back to the generation before. `rollback` does so by hand.
- **Only what changed is touched:** the other services run on.
- **Clean ends:** a program is asked to stop with Ctrl-Break, and all its processes end
  with it.
- **Logs** for each service, which are rotated, followed and filtered by time.
- **An account for each service** (`NT SERVICE\nix-NAME`), with a log and a state folder
  that other users cannot read.
- **Updates itself** while the services run, and updates nova-nix where the
  configuration names a release (`nova.nix`).
- **`services.openssh`** as a first ready-made module.

## What it consists of

Lines of Rust without blank lines, comments and tests, counted on 2026-12-28. The
programs share a library, so the last column, an estimate, counts the parts of it that
each one uses.

| Program | Its task | Own lines | With the library |
|---|---|---:|---:|
| `systemw-host` | runs one service's program | 186 | about 1300 |
| `systemw-manager` | timers, and the order at boot | 149 | about 1400 |
| `systemw-activate` | brings Windows to a generation | 236 | about 1600 |
| `systemw` | builds, switches, goes back | 189 | about 1700 |
| `systemctl` | shows and controls services | 127 | about 1300 |
| `journalctl` | reads logs | 113 | about 850 |
| the library | | 1663 | |
| **together** | | **2663** | |

There are about 210 lines of unit tests besides, and 220 lines of Nix.

**Derivations:** three are systemw's own. One is a `mkDerivation` written here, the
generation, which holds the manifest of all services. Two are made by nova-pkgs'
`buildRustPackage`, each with one more for its vendored crates: `systemw`, with all six programs, and `mytest`, the test program
of the examples. A configuration without `mytest` needs two.

Below them is the whole toolchain of nova-pkgs, down to its bootstrap seed. The example
below comes to 437 derivations, of which 166 are downloads and 271 are builds. Many of
those are plain `derivation` calls and not `mkDerivation`. A build takes what is in the
store already.

## Install

1. Install nova-nix for every user, in an elevated PowerShell. It takes over ten
   minutes:

   ```powershell
   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/Novavero-AI/install-nova-nix/v1/install.ps1))) -Daemon
   ```

2. Build systemw, in a new elevated PowerShell in this folder. The PATH of this
   window needs it by hand:

   ```powershell
   $b = "$(nova-nix build . -A package --store daemon --no-out-link)\bin"
   $env:PATH = "$b;$env:PATH"
   ```

The first `switch` puts `systemw`, `systemctl` and `journalctl` on the PATH of every new
terminal, and sets up the services `systemw-manager` and `systemw-activate`. The tools are
those of the generation in force, through the link `C:\Program Files\systemw\bin`.

## Configure

One file says which services the PC has: `C:\ProgramData\systemw\configuration.nix`,
which only administrators can change. `systemw switch` does this with it:

1. nova-nix evaluates it, checks the options, and builds the programs and a *generation*,
   which is a list of all services.
2. The generation is compared with what the PC runs. Services are added, changed and
   removed accordingly, and started in order.
3. Where one fails, everything goes back to the generation before.

So a service is never installed or removed by hand: it is there because the file names
it, and gone after the next switch where the file does not.

### Example: three services that depend on each other

`web` requires `migrate`, which requires `database`:

```nix
# Three services that depend on each other: database <- migrate <- web.
let
  nova = import C:/path/to/systemw { };
  # Stands in for your own programs: answers "hello from mytest" on a port.
  demo = port: [ "${nova.mytest}/bin/mytest.exe" "--port" (toString port) ];
in
nova.system {
  modules = [
    {
      windows.services = {
        database = {
          description = "Listens after three seconds";
          argv = demo 9601;
          environment.MYTEST_DELAY_MS = "3000";
          ready.tcp = 9601; # it counts as started once this port is open
        };

        migrate = {
          description = "Does its work once the database is ready, and ends";
          type = "oneshot";
          remainAfterExit = true; # so that web can require it
          argv = demo 0;
          environment.MYTEST_ONCE = "0"; # ends at once, with this exit code
          requires = [ "database" ];
        };

        web = {
          description = "Starts once migrate has succeeded";
          argv = demo 9602;
          ready.tcp = 9602;
          requires = [ "database" "migrate" ];
          restart = "always";
        };
      };
    }
  ];
}
```

This is [examples/configuration.nix](examples/configuration.nix), with the path of this
folder in place of `../.`. `demo` stands in for programs of your own: `argv` takes the
full path of any `.exe`, such as `[ "C:/apps/web.exe" "--port" "8080" ]`.

```
> systemw switch
started nix-database         ready after three seconds
started nix-migrate
started nix-web
> systemctl list-dependencies web
web
  database (requires)
  migrate (requires)
    database (requires)
> systemctl stop database
stopped nix-web too, which requires database
stopped nix-migrate too, which requires database
> systemctl start web           starts all three again, in order
```

After a restart Windows starts all three again in the same order. That was seen with two
services where one requires the other, and not yet with this example.

### More options

`nix/services.nix` has every option of a service, and `tests/mytest.nix` shows how to
write a module with a `services.NAME.enable` of its own. Whoever can change the file,
or this folder, decides what an administrator's next switch runs.

## systemw: switch

```
systemw switch --dry-run                     say what would change
systemw switch                               change it
systemw switch PATH                          use another file than the one above
systemw rollback [NUMBER]                    go to the generation before, or to NUMBER
systemw history                              list the generations
systemw uninstall                            remove all services and the tools from the
                                                 PATH; logs, state and generations stay
```

A service that is taken out of the configuration is removed by the next switch.

## systemctl: look at services and control them

```
systemctl list                      every service, its state and process
systemctl status NAME               state, program, and the last 10 lines of its log
systemctl start NAME                start it, and what it requires and wants
systemctl stop NAME                 stop it, and what requires it
systemctl restart NAME              both; what was stopped along starts again
systemctl cat NAME                  its unit, as JSON
systemctl list-timers               when timers elapse next, and did last
systemctl list-dependencies NAME    what it waits for, as a tree
```

NAME is the name in the configuration. Windows' own tools show it as `nix-NAME`.
`start` and `stop` last until the next start of Windows.

## journalctl: read logs

```
journalctl                           the logs of every service, by time
journalctl -u NAME                   of one; -u can be given more than once
journalctl -u NAME -n 100            the last 100 lines
journalctl -u NAME --since 1h        since then: 45s, 30m, 2h, 1d
journalctl -u NAME -f                the last 10 lines, and new ones until Ctrl-C
journalctl --manager                 the log of systemw-manager: boots, timers
journalctl -u NAME --json            a JSON object per line
```

A line of the program's error output is marked `!`, and one of systemw's own, such
as `ready`, is marked `*`:

```
2026-12-27 04:08:09 web !: a line on stderr
2026-12-27 04:08:09 web *: ready
```

It needs an elevated terminal. A `native` service, such as `services.openssh`, writes
no log here, since Windows runs its program directly.

## How it works

- `systemw-host` runs one service's program: its output goes to the log, its processes
  are in a job that ends with it, and Ctrl-Break asks it to stop.
- `systemw-manager` starts services at their times (`startAt`), and at boot those with
  `after` or `wants`, which Windows has no notion of. Services run on without it.
- `systemw-activate` brings Windows to a generation. Where a service does not start, or
  the switch is cut off, it goes back to the generation before.

Programs that run as SYSTEM are copied to `C:\Program Files\systemw`, since the
account of nova-nix's service can write the store. Everything else is in
`C:\ProgramData\systemw`.

## Limits

- `ready` is the way to have a program that fails just after its start undo a switch.
- `nova.nix` updates nova-nix with its installer, as the administrator who runs the
  switch. An update has not been tested against a newer release yet.
- Not tested yet: the order that `after` gives at boot, and how services stop when
  Windows shuts down.
- nova-nix's service starts about two minutes after Windows. A switch before that may fail.
- There is no socket activation, reload or resource limit, and no service of a user's.

## Tests

`nova-nix build . -A package --store daemon` runs the unit tests. `tests/live/run.ps1`
and `tests/live/update.ps1` register services on the PC and remove them again.

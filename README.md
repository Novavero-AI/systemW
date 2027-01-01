# systemw

A replacement for systemd on Windows: services are declared in Nix, with the module
system and the option names of NixOS, and one command brings the PC to what the
configuration says. [docs/spec.md](docs/spec.md) says what is still to
come. It is written in Rust and built by
[nova-nix](https://github.com/Novavero-AI/nova-nix) in its sandbox.

This repository has the programs. The package that builds them, and the options a
configuration sets, are in nova-pkgs, in `pkgs/by-name/sy/systemw`. For now that is the
branch [`systemw` of nixcloud/nova-pkgs](https://github.com/nixcloud/nova-pkgs/tree/systemw).

It does not replace Windows' own Service Control Manager (SCM) but builds on it. Every
service is an ordinary Windows service with an account of its own, which `services.msc`
and `sc.exe` show too. What the SCM lacks is added: readiness, timers, a restart
policy, logs, generations and rollback.

| On NixOS | Here |
|---|---|
| `/etc/nixos/configuration.nix` | `C:\ProgramData\nova-nix\configuration.nix` |
| `nixos-rebuild switch` | `novaos-rebuild switch` |
| `systemd.services.NAME` | `windows.services.NAME` |
| `systemctl`, `journalctl` | the same, for the services of the configuration |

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

| Program | Its task |
|---|---|
| `novaos-rebuild` | builds a configuration, switches to it, goes back |
| `systemctl` | shows and controls services |
| `journalctl` | reads logs |
| `systemw-host` | runs one service's program |
| `systemw-manager` | timers, and the order at boot |
| `systemw-activate` | brings Windows to a generation |

They are one crate, built by nova-pkgs' `buildRustPackage`. A generation is one more
derivation, which holds the manifest of all services. The module system is nixpkgs',
which nova-pkgs has in its `lib`.

## Install

1. Install nova-nix for every user, in an elevated PowerShell. It takes over ten
   minutes:

   ```powershell
   & ([scriptblock]::Create((irm https://raw.githubusercontent.com/Novavero-AI/install-nova-nix/v1/install.ps1))) -Daemon
   ```

2. Fetch nova-pkgs and build systemw, in a new PowerShell. The PATH of this window
   needs it by hand:

   ```powershell
   git clone -b systemw https://github.com/nixcloud/nova-pkgs.git
   cd nova-pkgs
   $b = "$(nova-nix build . -A systemw --store daemon --no-out-link)\bin"
   $env:PATH = "$b;$env:PATH"
   ```

3. `novaos-rebuild edit` begins a configuration, and `novaos-rebuild switch` brings the PC to it.

The first `switch` puts `novaos-rebuild`, `systemctl` and `journalctl` on the PATH of every new
terminal, and sets up the services `systemw-manager` and `systemw-activate`. The tools are
those of the generation in force, through the link `C:\Program Files\systemw\bin`.

## Configure

One file says which services the PC has: `C:\ProgramData\nova-nix\configuration.nix`,
which only administrators can change. `novaos-rebuild edit` opens it in `VISUAL`, `EDITOR` or
Notepad, without rights, and saves it with them once it evaluates. `novaos-rebuild edit web.nix`
does so with a file beside it, for `imports = [ ./web.nix ];`. Nothing secret belongs in
these files, since every user can read them. `novaos-rebuild switch` does this with the file:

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
  pkgs = import C:/path/to/nova-pkgs { };
  # Stands in for your own programs: answers "hello from mytest" on a port.
  mytest = import C:/path/to/systemW/tests/mytest { inherit pkgs; };
  demo = port: [ "${mytest}/bin/mytest.exe" "--port" (toString port) ];
in
pkgs.systemw.system {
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
```

This is [examples/configuration.nix](examples/configuration.nix). The paths are those of
your checkouts of nova-pkgs and of this repository. `demo` stands in for programs of your own: `argv` takes the
full path of any `.exe`, such as `[ "C:/apps/web.exe" "--port" "8080" ]`.

```
> novaos-rebuild switch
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

[`nix/services.nix`](https://github.com/nixcloud/nova-pkgs/blob/systemw/pkgs/by-name/sy/systemw/nix/services.nix)
of the package has every option of a service, and `tests/mytest.nix` shows how to
write a module with a `services.NAME.enable` of its own. A switch
refuses files of the configuration's folder that others than administrators can change.
What they import from elsewhere, such as a checkout of nova-pkgs, is not checked:
whoever can change that decides what the next switch runs.

## novaos-rebuild: switch

```
novaos-rebuild switch                 bring the PC to the configuration
novaos-rebuild dry-activate           say what a switch would change
novaos-rebuild build                  build it and print where it is
novaos-rebuild switch --rollback      go to the generation before
novaos-rebuild rollback --to N        go to generation N
novaos-rebuild list-generations       list the generations
novaos-rebuild edit [NAME.nix]        edit the configuration, or a file beside it
novaos-rebuild remove                 remove all services and the tools from the PATH;
                                      logs, state and generations stay
```

The words are those of `nixos-rebuild`; `remove` and `rollback --to` are additions.
`test` and `boot` are not there yet. `switch`, `dry-activate` and `build` take another
file with `--file FILE`, and a switch to it takes a window that runs as administrator.

| The terminal | What `switch` does |
|---|---|
| runs as administrator | switches at once |
| does not | shows what would change, and Windows asks |
| cannot show the prompt | ends with an error, and nothing has changed |

`build`, `dry-activate` and `list-generations` never ask.

The run with rights reads the file and
builds it again, and stops where the result is not the one that was shown.

A service that is taken out of the configuration is removed by the next switch.

## systemctl: look at services and control them

```
systemctl                           every service, its state and process
systemctl status NAME...            state, program, and the last 10 lines of its log
systemctl start NAME...             start it, and what it requires and wants
systemctl stop NAME...              stop it, and what requires it
systemctl restart NAME...           both; what was stopped along starts again
systemctl is-active NAME...         active, inactive, failed, activating, deactivating
systemctl cat NAME...               its unit, as JSON
systemctl list-timers               when timers elapse next, and did last
systemctl list-dependencies NAME    what it waits for, as a tree
```

NAME is the name in the configuration, with or without `.service`. Windows' own tools
show it as `nix-NAME`. `status` and `is-active` exit with 0 where all are active, 3
where one is not, and 4 where there is no such service. `start` and `stop` last until
the next start of Windows. Whether a service is there and starts with Windows is what
the configuration says, so `enable` and `disable` only name the place to say it.

## journalctl: read logs

```
journalctl                             the logs of every service, by time
journalctl -u NAME                     of one; -u can be given more than once
journalctl -u NAME -n 100              the last 100 lines
journalctl -u NAME -r                  the newest line first
journalctl -u NAME -S "1 hour ago"     since then: "2026-12-29 10:00", 10:00, today,
                                       yesterday, -1h; -U is up to then
journalctl -u NAME -f                  the last 10 lines, and new ones until Ctrl-C
journalctl -u systemw-manager          the log of the manager: boots, timers
journalctl -u NAME -o json             a JSON object per line; -o cat is the text alone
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
- `nova.nix` has the release it names install itself, which takes one after 0.25. This
  has not been tested yet, since it takes a release newer than the one installed.
- Not tested yet: Windows' prompt, the order that `after` gives at boot, a login over
  `services.openssh` as a user who is no administrator, and how services stop when
  Windows shuts down.
- nova-nix's service starts about two minutes after Windows. A switch before that may fail.
- There is no socket activation, reload or resource limit, and no service of a user's.

## Tests

`default.nix` has nova-pkgs' package build this checkout, in place of the commit the
package names. That runs the unit tests:

```powershell
nova-nix build --expr "import C:/path/to/systemW { pkgs = import C:/path/to/nova-pkgs { }; }" --store daemon
```

The live tests register services on the PC, and remove **every** service of systemw's at
the end. They need PowerShell 7 as administrator, and run one after another:

```powershell
foreach ($t in "run", "update", "global", "openssh") { pwsh -File tests\live\$t.ps1 -NovaPkgs C:\path\to\nova-pkgs }
```

`tests\live\after-boot.ps1` tests a restart, and says how.

## License

systemw is licensed under the [Apache License 2.0](LICENSE).

# systemw: services for a whole Windows PC, from one file

This is the working specification of systemw. It says what is there, what is to
be built, and how it goes together with `nova-nix pc`. The programs are in this
repository. The package and its options are in nova-pkgs, for now on the branch
`systemw` of `nixcloud/nova-pkgs`; paths in `lib`, `pkgs`, `NOTICE` and `LICENSES`
below are nova-pkgs'.

## Goal

An administrator describes the services of a PC in one file and switches to it,
as on NixOS:

```nix
let
  pkgs = import (builtins.fetchTarball { url = "..."; sha256 = "..."; }) { };
in
pkgs.systemw.system {
  imports = [ ./web.nix ];
  services.openssh.enable = true;
}
```

There are two scopes, each with a command of its own, as on NixOS:

| | System | User |
|---|---|---|
| On NixOS | `nixos-rebuild switch` | `home-manager switch` |
| File | `C:\ProgramData\nova-nix\configuration.nix` | `%APPDATA%\nova-nix\pc.nix` |
| Holds | services, later the firewall | programs, files, variables, registry values |
| Written by | administrators | the user |
| Command | `novaos-rebuild switch` | `nova-nix pc switch` |
| Done by | systemw | nova-nix |

Services are not in a user's file, for three reasons. A port can be had once, and
no rule says which user gets it. A file that any program of the user's can write
would decide what runs as SYSTEM. And a service has to outlive the account of
whoever set it up. Services of a user's own, as `systemctl --user` has them, can
come later as a scope of their own.

## State

The code was a repository of its own under the name `nova-system`, and was
renamed as it moved here:

| Before | Now | What it is |
|---|---|---|
| `nova-system` | `novaos-rebuild` | builds, switches, goes back, edits, removes |
| `nova-activate` | `systemw-activate` | the service that does a switch, as SYSTEM |
| `nova-manager` | `systemw-manager` | the service that runs timers and ordered starts |
| `nova-host` | `systemw-host` | runs a console program as a service, one for each |
| `svcctl` | `systemctl` | shows and controls services |
| `svclog` | `journalctl` | reads their logs |
| `C:\ProgramData\nova-system` | `C:\ProgramData\systemw` | generations, logs, state |
| `C:\Program Files\nova-system` | `C:\Program Files\systemw` | the programs that run with rights |

Services stay `nix-<name>` in the Service Control Manager (SCM), so the accounts
`NT SERVICE\nix-<name>` stay the same.

These work and are tested on a PC: dependencies (`requires`,
`bindsTo`, `wants`, `after`), readiness, restarts, timers, logs, generations,
rollback, going back where a switch fails or is cut off, and coming up after a
reboot. Not tested: a boot after a clean shutdown, `after` and `wants` at boot,
an update of nova-nix through a switch, a login over `services.openssh` as a user who
is no administrator, and Windows' prompt.

## How a switch works

1. The file is built with `nova-nix build --store daemon`. The result is a
   generation: a folder with `manifest.json`.
2. The programs of its systemw are copied to
   `C:\Program Files\systemw\versions\<name>`, which only administrators can
   write. The account of nova-nix's service can write the store, so nothing that
   runs with rights for long runs from there.
3. `systemw-activate` runs as a service, so a closed terminal does not stop it.
   It compares the manifest with what is registered, writes a journal, stops,
   changes and starts services in the order of their dependencies, and ends the
   journal.
4. Where a step fails it goes back to the generation before. Where the PC goes
   off, the next start of the service undoes what the journal names.

A service that systemw did not make is never changed: a clash of names is
refused before anything happens.

## The manifest

`manifest.json` is what Nix hands to the programs. Format 2:

```json
{
  "format": 2,
  "package": "C:/nix/store/<hash>-systemw-0.1.0",
  "sections": {
  "novaNix": { "version": "0.26.0.0", "archive": { "path": "...", "sha256": "..." } },
  "services": {
    "web": {
      "hash": "<sha256 of the unit>",
      "unit": {
        "name": "web",
        "description": "...",
        "argv": ["C:/.../web.exe", "--port", "80"],
        "environment": {},
        "type": "simple | oneshot | native",
        "account": "virtual | localService | networkService | system",
        "requires": ["db", "windows:Dnscache"],
        "bindsTo": [],
        "wants": [],
        "after": [],
        "ready": { "tcp": 80 },
        "remainAfterExit": false,
        "restart": "no | on-failure | always",
        "restartSec": 5,
        "timeoutStartSec": 90,
        "timeoutStopSec": 30,
        "startAt": null,
        "timer": { "persistent": true, "randomizedDelaySec": 0 },
        "listens": [80]
      }
    }
  }
  }
}
```

A field that is not known is refused, not passed over. `ready` is `null`,
`{ "tcp": PORT }`, `{ "pipe": NAME }` or `{ "exec": [PROGRAM, ...] }`.

Each kind of thing is a section, with its own comparison, apply and undo, and a
switch applies all sections or none. `services` is the first, `novaNix` is there
where the configuration names a release, and `firewall` is the next. A systemw that
does not know a section refuses the generation and names the section.

Format 1 had `nix` and `services` beside `package`. It is still read, and a
generation is written in the format it was read in, since a rollback brings back the
older programs too.

## Editing and switching

| Command | What it does | Rights |
|---|---|---|
| `novaos-rebuild switch [--file FILE]` | builds the file and switches to it | the prompt |
| `novaos-rebuild dry-activate [--file FILE]` | says what a switch would change | none |
| `novaos-rebuild build [--file FILE]` | builds it and prints where it is | none |
| `novaos-rebuild switch --rollback` | goes to the generation before | the prompt |
| `novaos-rebuild rollback [--to N] [--dry-run]` | goes to an earlier generation | the prompt; none for a dry run |
| `novaos-rebuild list-generations` | lists the generations | none |
| `novaos-rebuild edit [NAME.nix]` | edits a file as `sudoedit` does | the prompt, to save |
| `novaos-rebuild remove [--dry-run]` | removes every service that systemw made | the prompt; none for a dry run |

The words are those of `nixos-rebuild`, but for `rollback --to` and `remove`. Its `test`
and `boot` are not there yet: a generation that is not kept over a restart, and one that
waits for it, take a change to `systemw-activate`.

`novaos-rebuild edit` copies the file to a folder of the user's, starts the user's
editor on the copy without rights, evaluates the result, and puts it in place
with rights. A file that does not evaluate is not put in place.

### Rights

- The run without rights builds, and shows what would change. Then it asks for
  rights through the prompt of Windows, in the same window.
- The run with rights is given a verb, and never a path or a store path. It reads
  the protected file itself and builds it again, so another program of the user's
  cannot hand it a different one. If what it builds is not what was shown, it
  stops and says so.
- `switch --file` therefore takes a window that already runs as administrator.
- An administrator who signs in over the OpenSSH of Windows normally has full
  rights and gets no prompt.
- `C:\ProgramData\nova-nix` is made with a list of its own, since any user can
  make folders in `C:\ProgramData`: full control for SYSTEM and Administrators,
  read for Users. Where the folder is there and others can write it, the switch
  is refused. Nothing secret belongs in the file.
- A file that the configuration imports from a folder others can write is as
  good as writable by them. The README has to say so.

## systemctl and journalctl

They take the words of systemd, for the parts that exist here:

- `systemctl [list-units]`, `status`, `start`, `stop`, `restart`, `is-active`,
  `cat`, `list-timers`, `list-dependencies`. A name may end in `.service`.
- `systemctl enable` and `disable` change nothing: they name the option and the
  file to put it in.
- Exit status as systemd's: 0 for active, 3 for not active, 4 for no such unit.
- `journalctl -u NAME`, `-f`, `-n N`, `-r`, `-o json`, `-S`/`--since`,
  `-U`/`--until`. Times are `2026-12-29 10:00`, `today`, `yesterday`,
  `1 hour ago` or `-1h`.
- The manager's log is `journalctl -u systemw-manager`.

## Beside nova-nix pc

`novaos-rebuild` is to `nova-nix pc` what `nixos-rebuild` is to `home-manager`: one is for
the PC and one for a user, each with generations of its own. So nova-nix needs no change.
It was planned before that `nova-nix pc switch --system` hands over to systemw. That
would have been one command for both, but one that asks for rights in one scope and
refuses them in the other, which `pc` does, and a part in Haskell to keep in step.

The programs here, `novaos-rebuild` among them, are in Rust and stay so.

nova-nix's CI pins a commit of nova-pkgs, so the package lands there first.

## services.openssh

It runs the `sshd.exe` that comes with Windows, as `SYSTEM`, with a configuration
from the store. To do:

- Test a login as a user who is no administrator, which takes a second account.
- A package of OpenSSH in the set, so that Windows' own is not needed. That is a
  separate change.

Done: Windows' `sshd` makes the default host keys itself where they are missing. A
switch is refused where `sshd.exe` is not there, with the command that installs it,
and where another program listens on the port, with that program's name. The option
`listens` of a service does this for any port. `tests/live/openssh.ps1` signs in with
a key as an administrator.

## The module system

The options are NixOS modules: `mkOption`, `mkIf`, `mkDefault`, `imports` and
types. The code that reads them is nixpkgs'. Until step 2 it was fetched from
`nix-community/nixpkgs.lib`, a copy of nixpkgs' `lib` alone: a download of
344 KB that unpacks to 1.4 MB. The packages of nixpkgs were never fetched. That
dependency is gone too: the part that is needed is copied into nova-pkgs.

What is needed is more than `mkOption` and `mkIf`, which are a few lines each and
only mark a value. The work is in `evalModules`, which collects the modules,
merges their definitions by priority and checks their types. In nixpkgs,
`modules.nix`, `options.nix` and `types.nix` are 5048 lines without blank lines
and `#` comments, and they call functions of five more files. What is used here
came to about 3800 lines with comments, much of it the wording of errors.

Taken over:

- `evalModules` with `imports`, `config`, `options`, `specialArgs` and
  submodules; `mkOption`, `mkEnableOption`, `mkIf`, `mkMerge`, `mkDefault`,
  `mkForce`, `mkOverride`, `mkBefore` and `mkAfter`.
- The types `str`, `lines`, `strMatching`, `bool`, `int`, `ints.*`, `port`,
  `enum`, `listOf`, `nonEmptyListOf`, `attrsOf`, `nullOr`, `oneOf`, `attrTag`,
  `anything` and `submodule`.
- The helpers of `lib` that these call.

Left out: options that were renamed or removed, aliases, the making of manuals,
and every type that nothing here uses. Functions are taken or left whole, so a few
things nobody asked for came along, such as module classes.

Rules for the copy:

- It is in `lib/modules.nix`, `lib/options.nix`, `lib/types.nix` and
  `lib/module-helpers.nix`, and `lib/module-system.nix` puts them together.
  Functions keep nixpkgs' names, meaning and wording of errors, and their code
  is copied as it is and not written anew. A module of NixOS that uses only these
  functions reads the same, and a later version can be compared with it.
- Each file says at its top that it is adapted from nixpkgs, which file and
  commit it is from, and what was left out.
- `NOTICE` gets an entry with the files, the commit of nixpkgs itself (not that
  of the `nixpkgs.lib` copy) and the MIT License. The license's text and nixpkgs'
  copyright line are in `LICENSES/nixpkgs.txt` already, and are checked against
  the `COPYING` of that commit.
- Tests in `tests/eval/modules.nix`: priorities, merging, `mkIf`, submodules,
  each type, and what each refuses.
- Done before `nixpkgs.lib` was dropped: every configuration in `tests/live` and
  `examples` was evaluated with both, and the manifests were equal, letter by
  letter. So were the messages of eight errors, but for quotes outside ASCII.

## Updating nova-nix

`nova.nix.version` in the file brings nova-nix's service to a release. systemw
copies the archive to a folder that only administrators can write, checks its hash
there, unpacks it, and runs its `nova-nix self install --daemon --yes`. Refused are a
release older than the one installed, and an update to one before 0.26, which cannot
install itself. Not tested: it takes a release newer than the one a PC has.

## Where the source lives

- `Novavero-AI/systemW`, this repository, has the Rust source, its README, this
  specification, the example, the unit tests and the live tests, under the Apache
  License 2.0, as nova-nix.
- nova-pkgs has `pkgs/by-name/sy/systemw/package.nix`, which builds one commit of
  this repository by its hash, and a copy of its `Cargo.lock`, which evaluation
  reads. A tagged release takes the place of the commit before the pull request.
- The options in Nix are in nova-pkgs too, since they use its `lib` and its
  packages. The format of the manifest is what the two agree on, so a change of it
  is a new `format`.

`default.nix` here has that package build a checkout of this repository, for work on
both at once. A change goes in here first, and then nova-pkgs gets its commit and hash,
and its `Cargo.lock` where that changed.

## Steps

Each step ends with the unit tests, `tests/live/run.ps1` and
`tests/live/update.ps1` passing. Everything is built by nova-nix's daemon, in its
sandbox.

1. **Move and rename.** The code goes to `pkgs/by-name/sy/systemw`, on the
   current `main`, under the names above. `systemctl` and `journalctl` take the
   words above. **Done.**
2. **The module system in nova-pkgs**, as its section says, and `nixpkgs.lib`
   goes. **Done.**
3. **The global file.** `C:\ProgramData\nova-nix\configuration.nix`, format 2,
   the prompt, `edit`, `rollback --to` and `remove`. **Done.** The
   prompt itself has not been clicked through yet: `tests/live/global.ps1` runs with
   rights, and so never sees it.
4. **openssh and nova-nix**, as their sections say. **Done**, but for the tests that
   those sections name.
5. **`novaos-rebuild`**, in place of the command `systemw` and of a
   `nova-nix pc switch --system`. **Done.**
6. **The firewall**, a section of its own in the manifest. Rules are derived from
   the configuration, such as `services.openssh.openFirewall` and
   `networking.firewall.allowedTCPPorts`. They are limited to the service they
   are for where there is one, marked as systemw's, and switched and rolled back
   with the services.

Pull requests to nova-pkgs, each one change:

1. `buildRustPackage` runs its check for stray cargo configuration with `bash`.
   With busybox's `sh` it fails in the sandbox of the Windows service, since a
   subshell does not start there. Until then the package works around it.
2. The module system in `lib`, with its tests and its entry in `NOTICE`.
3. The package `systemw`, built from a release of `Novavero-AI/systemW`, with its
   options. Its programs go into `pkgs/library-names.json`.

## To decide

1. **One reader or two.** `pkgs.pc` has a reader of its own
   (`pc/read-settings.nix`), without `mkOption`, `mkIf` and `mkDefault`. With the
   module system in `lib` there are two. Proposed: `pc` stays as it is, and may
   move to the module system later.
2. **The name `novaos-rebuild`**, and that the PC and a user have a command each.

# Every kind of service and dependency at once. `db` listens only after 3 s.
let
  pkgs = import ../../../../../../. { };
  at = port: [ "${pkgs.systemw.mytest}/bin/mytest.exe" "--port" (toString port) ];
in
pkgs.systemw.system {
  imports = [
    {
      windows.services = {
        db = { argv = at 9401; environment.MYTEST_DELAY_MS = "3000"; ready.tcp = 9401; restartSec = 1; };
        setup = { type = "oneshot"; remainAfterExit = true; argv = at 0; environment.MYTEST_ONCE = "0"; };
        web = { argv = at 9402; requires = [ "db" "setup" "windows:Dnscache" ]; ready.tcp = 9402; };
        cache = { argv = at 9403; after = [ "web" ]; ready.tcp = 9403; };
        bound = { argv = at 9404; bindsTo = [ "cache" ]; ready.tcp = 9404; };
        job = { type = "oneshot"; argv = at 0; environment.MYTEST_ONCE = "0"; startAt = "*:*:0/10"; };
      };
    }
  ];
}

# A switch to this has to fail and leave the services as they were.
let
  pkgs = import ../../../../../../. { };
  at = port: [ "${pkgs.systemw.mytest}/bin/mytest.exe" "--port" (toString port) ];
in
pkgs.systemw.system {
  imports = [
    ../mytest.nix
    { services.mytest = { enable = true; port = 9322; }; windows.services = { bad = { argv = at 0; ready.tcp = 9411; environment.MYTEST_ONCE = "7"; }; }; }
  ];
}

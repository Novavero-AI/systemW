# A switch to this has to fail and leave the services as they were.
{ systemw, ... }:
systemw.system {
  imports = [
    ../mytest.nix
    { services.mytest = { enable = true; port = 9322; }; windows.services = { bad.argv = [ "C:/nowhere/missing.exe" ]; }; }
  ];
}

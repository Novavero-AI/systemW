# services.mytest: how a service's module looks.
{ config, lib, pkgs, ... }:
let
  cfg = config.services.mytest;
in
{
  options.services.mytest = {
    enable = lib.mkEnableOption "the test service";
    package = lib.mkOption { type = lib.types.package; default = import ./mytest { inherit pkgs; }; };
    port = lib.mkOption { type = lib.types.port; default = 9000; };
  };
  config = lib.mkIf cfg.enable {
    windows.services.mytest = {
      description = "systemw's test service";
      argv = [ "${cfg.package}/bin/mytest.exe" "--port" (toString cfg.port) ];
    };
  };
}

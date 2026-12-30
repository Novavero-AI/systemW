# What a configuration of these tests takes, for the folder of nova-pkgs:
#
#   import ./on.nix (import ./set.nix C:/path/to/nova-pkgs)
nova-pkgs:
let
  pkgs = import nova-pkgs { };
in
{
  inherit pkgs;
  systemw = import ../.. { inherit pkgs; };
  # mytest's arguments for a port.
  at = port: [ "${import ../mytest { inherit pkgs; }}/bin/mytest.exe" "--port" (toString port) ];
}

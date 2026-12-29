# nova.nix: the release of nova-nix this PC runs. `systemw switch` brings its
# daemon to it with nova-nix's own installer, which also sees to the build accounts.
{ config, lib, pkgs, ... }:
let
  inherit (lib) mkOption types;
  cfg = config.nova.nix;
in
{
  options.nova.nix = {
    version = mkOption {
      type = types.nullOr (types.strMatching "[0-9]+(\\.[0-9]+)+");
      default = null;
      example = "0.24.0.0";
      description = "null leaves nova-nix as it is. An older release than the PC has is refused.";
    };
    sha256 = mkOption { type = types.strMatching "[0-9a-f]{64}"; description = "The release's hash of nova-nix-windows-x64.zip, from its SHA256SUMS."; };
  };
  config.system.manifest.nix =
    if cfg.version == null then null else rec {
      inherit (cfg) version;
      archive = {
        path = "${pkgs.fetchurl { url = "https://github.com/Novavero-AI/nova-nix/releases/download/v${cfg.version}/nova-nix-windows-x64.zip"; inherit (cfg) sha256; }}";
        inherit (cfg) sha256;
      };
      installer = rec {
        path = "${pkgs.fetchurl { url = "https://raw.githubusercontent.com/Novavero-AI/install-nova-nix/9029566f159641c29f76ddf98dd542e8758bf877/install.ps1"; inherit sha256; }}";
        sha256 = "e1339d53df44016b4fede9c1b9c7c1d4d722b04d2a1d67aefbcad0bb3bc2c403";
      };
    };
}

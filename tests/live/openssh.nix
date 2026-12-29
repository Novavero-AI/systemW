# A second SSH server that this PC alone reaches, and the nova-nix it has.
(import ../../../../../../. { }).systemw.system {
  imports = [
    {
      services.openssh = { enable = true; ports = [ 2222 ]; listenAddresses = [ "127.0.0.1" ]; settings.PasswordAuthentication = false; };
      nova.nix = { version = "0.24.0.0"; sha256 = "3b9879da3bf5fbbb30897aa411b3f593cba48347a3f4b6a98bea108053d16356"; };
    }
  ];
}

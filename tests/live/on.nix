(import ../../../../../../. { }).systemw.system { imports = [ ../mytest.nix ]; services.mytest = { enable = true; port = 9321; }; }

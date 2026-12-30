# Three services that depend on each other: database <- migrate <- web.
# The paths are those of your checkouts of nova-pkgs and of this repository.
let
  pkgs = import C:/path/to/nova-pkgs { };
  # Stands in for your own programs: answers "hello from mytest" on a port.
  mytest = import ../tests/mytest { inherit pkgs; };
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

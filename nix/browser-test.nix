{ pkgs, runVM, browser, engine, webkitTests ? null }:

runVM {
  name = "browser-${engine}";
  memory = 3072;
  wayland = true;
  command = [
    "${pkgs.dbus}/bin/dbus-run-session"
    "--dbus-daemon=${pkgs.dbus}/bin/dbus-daemon"
    "--"
    "${browser}/bin/console-browser-check"
    "--guest-${engine}"
    "${browser}/bin/console-application-browser"
  ];
  module = {
    fonts.packages = [ pkgs.dejavu_fonts ];
    # This VM has no network interface. A missed block must reach the fixture
    # and fail the test, instead of appearing to pass because DNS is offline.
    networking.hosts."127.0.0.1" = [
      "ordinary.test"
      "google-analytics.com"
      "measurements.google-analytics.com"
      "notgoogle-analytics.com"
    ];
    systemd.services.console-test.environment.HOST_FILE = "/etc/hosts";
    systemd.services.console-test.serviceConfig.ExecStartPre = pkgs.lib.optional (webkitTests != null) webkitTests;
  };
}

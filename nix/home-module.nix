# Home Manager module: `scree web` as a user service, from belay's mkServiceModule.
#
# On macOS it installs a launchd agent; on Linux, a systemd user service.
# Output goes to ~/Library/Logs on macOS and the user journal on Linux
# (journalctl --user -u scree-web).
#
# The server listens on `services.scree-web.port`: 7733 by default, as
# `scree web` does, or a free port chosen at each start if set to 0. The CLI
# finds it over the control socket beside the database (`scree web status`).
{ self, belay }:
belay.lib.mkServiceModule {
  inherit self;
  optionName = "scree-web";
  pname = "scree";
  envPrefix = "SCREE";
  subcommand = "web";
  defaultPort = 7733;
  description = "scree web server";
  # Linking commits runs git, and neither launchd nor systemd has it on PATH.
  path = pkgs: [ pkgs.git ];
  restartSec = "5";
}

# Home Manager module: `scree web` as a user service.
#
# On macOS it installs a launchd agent; on Linux, a systemd user service.
# Output goes to ~/Library/Logs on macOS and the user journal on Linux
# (journalctl --user -u scree-web).
#
# The server listens on `services.scree-web.port`: 7733 by default, as
# `scree web` does, or a free port chosen at each start if set to 0. The CLI
# finds it over the control socket beside the database (`scree web status`).
self:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.scree-web;
  isDarwin = pkgs.stdenv.hostPlatform.isDarwin;
  isLinux = pkgs.stdenv.hostPlatform.isLinux;
  inherit (import (pkgs.path + "/nixos/lib/utils.nix") { inherit config lib pkgs; })
    escapeSystemdExecArgs;
in
{
  options.services.scree-web = {
    enable = lib.mkEnableOption "the scree web UI as a user service";

    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "scree.packages.\${system}.default";
      description = "The scree package to run. Install the same one for the CLI.";
    };

    port = lib.mkOption {
      type = lib.types.port;
      default = 7733;
      example = 0;
      description = ''
        The port, passed as `scree web --port`. The default, 7733, is also the
        `scree web` default. 0 picks a free port at each start. `scree web
        status` reports the bound port either way. If the port is taken, the
        server fails and the service manager keeps restarting it until the
        port is free.
      '';
    };

    extraArgs = lib.mkOption {
      type = lib.types.listOf lib.types.str;
      default = [ ];
      example = [ "--bind" "0.0.0.0" "--i-know-this-is-open" ];
      description = ''
        Further `scree web` flags. A non-loopback `--bind` is refused without
        `--i-know-this-is-open` and has no login: anyone who can reach the port
        can read and change tickets. Do not pass `--port`; set
        `services.scree-web.port` instead.
      '';
    };
  };

  config = lib.mkMerge [
    # macOS: launchd agent
    (lib.mkIf (cfg.enable && isDarwin) {
      launchd.agents.scree-web = {
        enable = true;
        config = {
          ProgramArguments = [ "${cfg.package}/bin/scree" "web" "--port" (toString cfg.port) ] ++ cfg.extraArgs;
          RunAtLoad = true;
          KeepAlive = true;
          EnvironmentVariables = {
            # launchd does not pass the shell's XDG_DATA_HOME, and the server and
            # CLI find each other through the database path.
            SCREE_DB = "${config.xdg.dataHome}/scree/scree.db";
            # Linking commits runs git, and launchd's PATH has no nix profile.
            PATH = "${lib.makeBinPath [ pkgs.git ]}:/usr/bin:/bin";
          };
          StandardOutPath = "${config.home.homeDirectory}/Library/Logs/scree-web.log";
          StandardErrorPath = "${config.home.homeDirectory}/Library/Logs/scree-web.err.log";
        };
      };
    })

    # Linux: systemd user service
    (lib.mkIf (cfg.enable && isLinux) {
      systemd.user.services.scree-web = {
        Unit.Description = "scree web server";
        Service = {
          # One string: Home Manager writes a list as one ExecStart line for
          # each word, which systemd refuses.
          ExecStart = escapeSystemdExecArgs
            ([ "${cfg.package}/bin/scree" "web" "--port" (toString cfg.port) ] ++ cfg.extraArgs);
          Restart = "always";
          RestartSec = "5";
          Environment = [
            # systemd does not pass the shell's XDG_DATA_HOME, and the server
            # and CLI find each other through the database path.
            "SCREE_DB=${config.xdg.dataHome}/scree/scree.db"
            # Linking commits runs git. Unlike launchd, systemd replaces the
            # whole PATH here, so keep the standard dirs on the end.
            "PATH=${lib.makeBinPath [ pkgs.git ]}:/run/current-system/sw/bin:/usr/local/bin:/usr/bin:/bin"
          ];
        };
        Install.WantedBy = [ "default.target" ];
      };
    })
  ];
}

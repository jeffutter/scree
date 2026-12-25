{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-utils.url = "github:numtide/flake-utils";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    crane.url = "github:ipetkov/crane";
    # The shared CLI contract; also supplies mkTool and mkServiceModule. Pin the release tag
    # here and in Cargo.toml, never a branch, so `nix flake update belay` cannot drift ahead
    # of what Cargo resolves. Seven places name the pin: the tag in Cargo.toml and flake.nix,
    # then Cargo.lock, flake.lock, and the three CI workflows. All seven must agree; the
    # `belay-pins` check verifies Cargo.toml tags, Cargo.lock sources, and workflow refs
    # against flake.lock. See docs/belay-findings.md "Re-lock" for the procedure.
    belay = {
      url = "github:jeffutter/belay?ref=v0.3.0";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.flake-utils.follows = "flake-utils";
      inputs.rust-overlay.follows = "rust-overlay";
      inputs.crane.follows = "crane";
      inputs.home-manager.follows = "home-manager";
    };
    # Used only by checks.home-module to evaluate the Home Manager module against
    # real option definitions, catching a wrong option name or type at check time.
    home-manager = {
      url = "github:nix-community/home-manager";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { self
    , nixpkgs
    , flake-utils
    , rust-overlay
    , crane
    , home-manager
    , belay
    ,
    }:
    {
      # `services.scree-web`: `scree web` as a user service (launchd on macOS, systemd on Linux).
      homeManagerModules.default = import ./nix/home-module.nix { inherit self belay; };
    }
    // flake-utils.lib.eachDefaultSystem (
      system:
      let
        overlays = [ (import rust-overlay) ];
        pkgs = import nixpkgs { inherit system overlays; };

        lib = nixpkgs.lib;

        # One rust-overlay toolchain for rustc, cargo, rustfmt and clippy.
        rustToolchain = pkgs.rust-bin.stable.latest.default;
        craneLib = (crane.mkLib pkgs).overrideToolchain (p: p.rust-bin.stable.latest.default);

        # Everything the build and the tests read: the manifests, clippy.toml, the
        # skill prose (skill/), the sources and the docs that src/web includes.
        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./clippy.toml
            ./src
            ./tests
            ./skill
            ./docs
          ];
        };

        envVars = lib.attrsets.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
          RUSTFLAGS = "-Clinker=clang -Clink-arg=--ld-path=${pkgs.mold}/bin/mold";
        };

        tool = belay.lib.mkTool {
          inherit pkgs craneLib src;
          pname = "scree";
          clippyToml = ./clippy.toml;
          # rusqlite uses the bundled feature, so the default (a C compiler) is enough.
          nativeCheckInputs = [ pkgs.git ];
          # tests/web_live.rs drives the /test/* routes of this feature.
          # Production code is linted with clippy.toml's disallowed lints; test code
          # (clippy-tests) reads the environment and prints skip notes, so it runs
          # with those two lints off.
          clippyExtraArgs = "--workspace --lib --bins --features test-routes -- -D warnings";
          clippyTestArgs = "--workspace --tests --features test-routes -- -D warnings -A clippy::disallowed_methods -A clippy::disallowed_macros";
          nextestExtraArgs = "--workspace --features test-routes";
          extraChecks = {
            inherit herdr-mod;
            home-module = home-module-check;
            inherit belay-pins;
          };
        };
        scree = tool.package;

        # Assert that every place naming a belay revision agrees with flake.lock.
        # A mismatch produces a failing derivation so other checks still evaluate.
        belay-pins =
          let
            lockData = builtins.fromJSON (builtins.readFile ./flake.lock);
            lockedRev = lockData.nodes.belay.locked.rev;
            lockedRef = lockData.nodes.belay.original.ref or null;
            belayUrl = "https://github.com/jeffutter/belay";
            # --- Cargo.lock arm: every git+ source must end with lockedRev ---
            cargoLock = builtins.fromTOML (builtins.readFile ./Cargo.lock);
            gitPackages = builtins.filter
              (p: builtins.hasAttr "source" p && lib.strings.hasPrefix "git+" p.source)
              cargoLock.package;
            cargoMismatches = builtins.filter
              (p: lib.last (lib.splitString "#" p.source) != lockedRev)
              gitPackages;
            # --- Cargo.toml arm: each belay dep must pin rev or tag consistently ---
            cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
            depSections = [ "dependencies" "dev-dependencies" "build-dependencies" ];
            tomlEntries = lib.flatten (map
              (section: lib.mapAttrsToList
                (name: spec: { inherit name spec; })
                (cargoToml.${section} or { }))
              depSections);
            cargoTomlMismatches = builtins.filter
              (e:
                builtins.isAttrs e.spec
                && (e.spec.git or "") == belayUrl
                && !(
                  (e.spec ? rev && lib.strings.hasPrefix e.spec.rev lockedRev)
                  || (lockedRef != null && e.spec ? tag && e.spec.tag == lockedRef)
                ))
              tomlEntries;
            # --- Workflow arm: each file must contain @<lockedRev> ---
            workflows = [ "ci.yml" "cd.yml" "audit.yml" ];
            workflowMismatches = builtins.filter
              (f: !(lib.strings.hasInfix "@${lockedRev}" (builtins.readFile ./.github/workflows/${f})))
              workflows;
            ok = cargoMismatches == [ ] && cargoTomlMismatches == [ ] && workflowMismatches == [ ];
            failMsg = lib.concatStringsSep "\n" (
              [ "belay pin mismatch (locked rev: ${lockedRev}, locked ref: ${lockedRef})" ]
              ++ map (p: "  Cargo.lock: ${p.name} source does not end with #${lockedRev}") cargoMismatches
              ++ map (e: "  Cargo.toml: ${e.name} pins neither rev prefixing ${lockedRev} nor tag matching ${lockedRef}") cargoTomlMismatches
              ++ map (f: "  .github/workflows/${f} does not reference @${lockedRev}") workflowMismatches
            );
          in
          if ok then
            pkgs.runCommand "belay-pins-ok" { } "echo 'all belay pins match' > $out"
          else
            pkgs.runCommand "belay-pins-fail" { inherit failMsg; } "echo \"$failMsg\" >&2 && exit 1";

        # The Herdr mod (herdr/scree/mods/scree), laid out as a Herdr home's mods/ folder so
        # another flake can link $out/mods/scree into ~/.config/herdr-app/mods/. The mod's
        # scree binary is pinned to this flake's package. The node test of the mod's pure
        # helpers and click-path guards runs first, so a broken mod fails the build.
        herdr-mod = pkgs.runCommand "scree-herdr-mod" { nativeBuildInputs = [ pkgs.nodejs ]; } ''
          mkdir -p $out/mods
          cp -r ${./herdr/scree/mods/scree} $out/mods/scree
          chmod -R u+w $out/mods/scree
          node $out/mods/scree/scree.test.mjs
          substituteInPlace $out/mods/scree/main.js --replace-fail "@scree@" "${scree}/bin/scree"
        '';

        # Evaluate the Home Manager module for both Linux and Darwin homes.
        # Uses a stub scree package so cross-eval doesn't need the real binary.
        # Asserts expected declarations; dumps both as JSON for inspection.
        # A Linux host also builds its own unit file and checks the rendered lines.
        home-module-check =
          let
            stubScree = pkgs.writeShellScriptBin "scree" "";
            evalFor = sys:
              let
                hmPkgs = import nixpkgs { system = sys; };
              in
              home-manager.lib.homeManagerConfiguration {
                pkgs = hmPkgs;
                modules = [
                  (import ./nix/home-module.nix { inherit self belay; })
                  {
                    home.username = "tester";
                    home.homeDirectory = "/home/tester";
                    home.stateVersion = "25.11";
                    programs.home-manager.enable = true;
                    services.scree-web = {
                      enable = true;
                      package = stubScree;
                      extraArgs = [ "--bind" "0.0.0.0" ];
                    };
                  }
                ];
              };
            linuxCfg = evalFor "x86_64-linux";
            darwinCfg = evalFor "aarch64-darwin";
            linuxJson = builtins.toJSON linuxCfg.config.systemd.user.services.scree-web;
            darwinJson = builtins.toJSON darwinCfg.config.launchd.agents.scree-web.config;
            # Only a Linux host can build the unit file that Home Manager renders.
            checkUnit =
              let
                unit = (evalFor system).config.xdg.configFile."systemd/user/scree-web.service".source;
              in
              ''
                cp ${unit} $out/scree-web.service
                if [[ $(grep -c '^ExecStart=' $out/scree-web.service) != 1 ]]; then
                  echo "FAIL: scree-web.service must have one ExecStart line"
                  cat $out/scree-web.service >&2
                  exit 1
                fi
              '';
          in
          pkgs.runCommand "home-module-check"
            {
              nativeBuildInputs = [ pkgs.jq ];
              passAsFile = [ "linuxJson" "darwinJson" ];
              inherit linuxJson darwinJson;
            }
            (''
              mkdir $out

              # Linux assertions
              jq -e '.Install.WantedBy == ["default.target"]' < "$linuxJsonPath" > /dev/null \
                || { echo "FAIL: Linux Install.WantedBy"; cat "$linuxJsonPath" | jq . >&2; exit 1; }
              jq -e '.Service.Restart == "always"' < "$linuxJsonPath" > /dev/null \
                || { echo "FAIL: Linux Service.Restart"; exit 1; }
              jq -e '.Service.Environment | map(fromjson) | any(startswith("SCREE_DB=") and contains("scree/scree.db"))' \
                < "$linuxJsonPath" > /dev/null \
                || { echo "FAIL: Linux SCREE_DB env"; exit 1; }
              jq -e '.Service.Environment | map(fromjson) | any(startswith("PATH=") and contains("git"))' \
                < "$linuxJsonPath" > /dev/null \
                || { echo "FAIL: Linux PATH with git"; exit 1; }
              jq -e '.Service.ExecStart
                  | length == 1 and (.[0] | contains("7733") and contains("--bind") and contains("0.0.0.0"))' \
                < "$linuxJsonPath" > /dev/null \
                || { echo "FAIL: Linux ExecStart is not one entry with every word"; jq .Service.ExecStart "$linuxJsonPath" >&2; exit 1; }

              # Darwin assertions
              jq -e '.KeepAlive == true' < "$darwinJsonPath" > /dev/null \
                || { echo "FAIL: Darwin KeepAlive"; exit 1; }
              jq -e '.RunAtLoad == true' < "$darwinJsonPath" > /dev/null \
                || { echo "FAIL: Darwin RunAtLoad"; exit 1; }

              cp "$linuxJsonPath" $out/linux.json
              cp "$darwinJsonPath" $out/darwin.json
              echo "home-module-check passed" > $out/result.txt
            ''
            + lib.optionalString pkgs.stdenv.hostPlatform.isLinux checkUnit);
      in
      {
        packages = {
          default = scree;
          inherit (tool) skill;
          inherit herdr-mod;
        };

        checks = tool.checks;

        devShells.default = pkgs.mkShell ({
          packages = [
            rustToolchain
            pkgs.cargo-nextest
            pkgs.cargo-release
            pkgs.cargo-watch
            pkgs.clang
            pkgs.sqlite
          ] ++ lib.optionals pkgs.stdenv.hostPlatform.isLinux [ pkgs.mold ];
        } // envVars);

        # `nix develop .#demo`: tools to record the terminal captures of demo/video/.
        # scree comes from this flake's package so the recording matches a release build.
        devShells.demo = pkgs.mkShell {
          packages = [
            scree
            pkgs.asciinema-agg
            pkgs.ffmpeg
            pkgs.jq
            pkgs.git
            pkgs.python3
          ];
          # The font demo/video draws its terminals in.
          MAPLE_FONT_DIR = "${pkgs.maple-mono.NF}/share/fonts";
        };

        formatter = pkgs.nixpkgs-fmt;
      }
    );
}

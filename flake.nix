{
  description = "Majjit: A TUI to manipulate the Jujutsu DAG";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  };

  outputs =
    {
      self,
      nixpkgs,
    }:
    let
      systems = [
        "aarch64-darwin"
        "aarch64-linux"
        "x86_64-darwin"
        "x86_64-linux"
      ];

      forAllSystems = nixpkgs.lib.genAttrs systems;

      mkMajjit =
        pkgs:
        pkgs.rustPlatform.buildRustPackage {
          pname = "majjit";
          version = "0.1.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          nativeCheckInputs = [ pkgs.jujutsu ];
          cargoBuildFlags = [
            "--bin"
            "majjit"
          ];
          cargoTestFlags = [
            "--workspace"
            "--exclude"
            "majjit-nvim"
          ];
        };

      mkMajjitNvim =
        pkgs:
        let
          testEnv = pkgs.symlinkJoin {
            name = "majjit-nvim-test-env";
            paths = [
              pkgs.difftastic
              pkgs.jujutsu
              pkgs.neovim
              (pkgs.vimUtils.packDir {
                majjit-test.start = [
                  pkgs.vimPlugins.nui-nvim
                  pkgs.vimPlugins.plenary-nvim
                ];
              })
            ];
          };
        in
        pkgs.rustPlatform.buildRustPackage {
          pname = "majjit-nvim";
          version = "0.1.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          nativeInstallCheckInputs = [ testEnv ];
          passthru = {
            inherit testEnv;
            dependencies = [ pkgs.vimPlugins.nui-nvim ];
          };
          cargoBuildFlags = [
            "-p"
            "majjit-nvim"
          ];
          doCheck = false;
          doInstallCheck = true;
          postInstall = ''
            mkdir -p $out/lua $out/plugin
            mv $out/lib/libmajjit${pkgs.stdenv.hostPlatform.extensions.sharedLibrary} $out/lua/majjit.so
            cp -r lua/majjit $out/lua/majjit
            cp plugin/*.lua $out/plugin/
            rmdir $out/lib
          '';
          installCheckPhase = ''
            runHook preInstallCheck
            HOME=$TMPDIR nvim --clean -i NONE --headless --cmd "set rtp^=$out packpath^=${testEnv}" -l crates/majjit-nvim/tests/plugin.lua
            for spec in crates/majjit-nvim/tests/difftastic/*_spec.lua; do
              HOME=$TMPDIR nvim --clean -i NONE --headless --cmd "set rtp^=$out packpath^=${testEnv}" -l crates/majjit-nvim/tests/difftastic/minimal_init.lua "$spec"
            done
            runHook postInstallCheck
          '';
        };
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = import nixpkgs { inherit system; };
        in
        {
          default = mkMajjit pkgs;
          majjit = mkMajjit pkgs;
          majjit-nvim = mkMajjitNvim pkgs;
        }
      );

      overlays.default = final: prev: {
        majjit = mkMajjit final;
      };
    };
}

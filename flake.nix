{
  description = "Majjit: A TUI to manipulate the Jujutsu DAG";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";

  outputs =
    { self, nixpkgs }:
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
        pkgs.rustPlatform.buildRustPackage {
          pname = "majjit-nvim";
          version = "0.1.0";
          src = self;
          cargoLock.lockFile = ./Cargo.lock;
          nativeInstallCheckInputs = [
            pkgs.jujutsu
            pkgs.neovim
          ];
          cargoBuildFlags = [
            "-p"
            "majjit-nvim"
          ];
          doCheck = false;
          doInstallCheck = true;
          postInstall = ''
            mkdir -p $out/lua
            mv $out/lib/libmajjit${pkgs.stdenv.hostPlatform.extensions.sharedLibrary} $out/lua/majjit.so
            rmdir $out/lib
          '';
          installCheckPhase = ''
            runHook preInstallCheck
            HOME=$TMPDIR nvim --clean -i NONE --headless --cmd "set rtp^=$out" -l crates/majjit-nvim/tests/plugin.lua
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

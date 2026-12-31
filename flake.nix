{
  description = "Phos compiler and command line tools";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  # Newer nixpkgs no longer exposes the Intel macOS toolchain.
  inputs.intelMac.url = "github:NixOS/nixpkgs/nixpkgs-26.05-darwin";

  outputs = { self, nixpkgs, intelMac }:
    let
      systems = [ "aarch64-darwin" "x86_64-darwin" "aarch64-linux" "x86_64-linux" ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system:
        let input = if system == "x86_64-darwin" then intelMac else nixpkgs;
        in f input.legacyPackages.${system});
    in {
      packages = forAllSystems (pkgs: {
        default = pkgs.rustPlatform.buildRustPackage {
          pname = "phos";
          version = (builtins.fromTOML (builtins.readFile ./phos/Cargo.toml)).package.version;
          src = pkgs.lib.cleanSourceWith {
            src = ./phos;
            filter = path: type: baseNameOf path != "target" && pkgs.lib.cleanSourceFilter path type;
          };
          cargoLock.lockFile = ./phos/Cargo.lock;
          PHOS_BUNDLE_DIR = if builtins.pathExists ./stdlib then
            pkgs.lib.cleanSourceWith {
              src = ./stdlib;
              filter = path: type: baseNameOf path != ".dev" && pkgs.lib.cleanSourceFilter path type;
            }
            else "no-stdlib";
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postPatch = pkgs.lib.optionalString (self ? rev) ''
            echo '${self.rev}' > build/revision.txt
          '';
          # Run the compiler and CLI unit tests in the Nix sandbox.
          cargoTestFlags = [ "--lib" "--bins" ];
          # Phos invokes the Rust toolchain again when compiling user programs.
          postInstall = ''
            wrapProgram "$out/bin/phos" \
              --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.rustc pkgs.stdenv.cc pkgs.stdenv.cc.bintools pkgs.git ]}
          '';
          meta.mainProgram = "phos";
        };
      });

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [ rustc cargo rustfmt clippy git changie ];
          shellHook = ''
            export PHOS_HOME="''${PHOS_HOME:-$PWD/.dotfiles/.phos}"
          '';
        };
      });
    };
}

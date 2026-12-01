{
  description = "fastliteral - fast drop-in Rust replacement for ast.literal_eval";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems =
        f:
        nixpkgs.lib.genAttrs systems (
          system:
          f {
            inherit system;
            pkgs = import nixpkgs { inherit system; };
          }
        );

      mkDevShell =
        {
          pkgs,
          pythonPkg,
          venvDir ? ".venv",
        }:
        let
          pythonEnv = pythonPkg.withPackages (
            ps: with ps; [
              pip
              pytest
              hypothesis
              pyperf
              twine
            ]
          );
        in
        pkgs.mkShell {
          packages =
            [
              pythonEnv
              pkgs.rustc
              pkgs.cargo
              pkgs.clippy
              pkgs.rustfmt
              pkgs.maturin
              pkgs.ruff
              pkgs.ty
              pkgs.uv
              pkgs.pkg-config
              pkgs.resvg
            ]
            ++ pkgs.lib.optionals pkgs.stdenv.isDarwin [
              pkgs.libiconv
            ];

          env = {
            PYO3_PYTHON = "${pythonEnv}/bin/python3";
            RUST_BACKTRACE = "1";
          };

          shellHook = ''
            VENV_DIR="${venvDir}"
            EXPECTED_HOME="${pythonEnv}/bin"
            if [ ! -d "$VENV_DIR" ] || ! grep -Fq "home = $EXPECTED_HOME" "$VENV_DIR/pyvenv.cfg" 2>/dev/null; then
              rm -rf "$VENV_DIR"
              "${pythonEnv}/bin/python3" -m venv --system-site-packages "$VENV_DIR"
            fi
            export VIRTUAL_ENV="$PWD/$VENV_DIR"
            export PATH="$VIRTUAL_ENV/bin:$PATH"
            SITE_PACKAGES="$VIRTUAL_ENV/${pythonPkg.sitePackages}"
            export PYTHONPATH="$PWD/python:$SITE_PACKAGES''${PYTHONPATH:+:$PYTHONPATH}"
          '';
        };
    in
    {
      devShells = forAllSystems (
        { pkgs, ... }:
        {
          default = mkDevShell {
            inherit pkgs;
            pythonPkg = pkgs.python313;
            venvDir = ".venv";
          };
          py311 = mkDevShell {
            inherit pkgs;
            pythonPkg = pkgs.python311;
            venvDir = ".venv-py311";
          };
          py312 = mkDevShell {
            inherit pkgs;
            pythonPkg = pkgs.python312;
            venvDir = ".venv-py312";
          };
          py313 = mkDevShell {
            inherit pkgs;
            pythonPkg = pkgs.python313;
            venvDir = ".venv";
          };
          py314 = mkDevShell {
            inherit pkgs;
            pythonPkg = pkgs.python314;
            venvDir = ".venv-py314";
          };
        }
      );
    };
}

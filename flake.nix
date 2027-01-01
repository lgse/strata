{
  description = "Strata, a keyboard-first file manager for Linux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  # Offered to someone who runs a command on this flake. A configuration that takes the flake
  # as an input names the cache in its own `nix.settings`.
  nixConfig = {
    extra-substituters = [ "https://strata.cachix.org" ];
    extra-trusted-public-keys = [ "strata.cachix.org-1:XQpDy5O4pFmh+obrlLbSOyYdUetActO5nHEb6RjitJk=" ];
  };

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = nixpkgs.lib.genAttrs systems;
      buildCommit = self.shortRev or self.dirtyShortRev or null;
      homeModule = import ./nix/home-module.nix self;
    in
    {
      packages = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          strata = pkgs.callPackage ./package.nix { inherit buildCommit; };
          strata-minimal = pkgs.callPackage ./package.nix {
            inherit buildCommit;
            onlineSupport = false;
            previewsSupport = false;
            pluginsSupport = false;
            rarSupport = false;
          };
        in
        {
          inherit strata strata-minimal;
          default = strata;
        }
      );

      # Builds Strata against the nixpkgs the overlay is applied to, so that build is not the
      # one the binary cache serves.
      overlays.default = final: _prev: {
        strata = final.callPackage ./package.nix { inherit buildCommit; };
        strata-minimal = final.callPackage ./package.nix {
          inherit buildCommit;
          onlineSupport = false;
          previewsSupport = false;
          pluginsSupport = false;
          rarSupport = false;
        };
      };

      nixosModules.default = import ./nix/nixos-module.nix self;
      homeManagerModules.default = homeModule;
      homeModules.default = homeModule;

      devShells = forAllSystems (
        system:
        let
          pkgs = nixpkgs.legacyPackages.${system};
          inherit (self.packages.${system}) strata;
        in
        {
          default = pkgs.mkShell {
            inputsFrom = [ strata ];
            packages = [
              pkgs.clippy
              pkgs.rustfmt
              pkgs.rust-analyzer
              pkgs.nixfmt
            ]
            ++ strata.runtimeHelpers;
            RUST_SRC_PATH = pkgs.rustPlatform.rustLibSrc;
            # A cargo-built binary has no run path for the libraries it loads by name.
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath strata.runtimeLibraries;
          };
        }
      );

      formatter = forAllSystems (system: nixpkgs.legacyPackages.${system}.nixfmt);

      checks = forAllSystems (
        system:
        let
          inherit (self.packages.${system}) strata strata-minimal;
        in
        {
          inherit strata strata-minimal;
          inherit (strata) fileChooserPortal fileManagerService;
          modules = import ./nix/checks.nix {
            inherit self nixpkgs;
            pkgs = nixpkgs.legacyPackages.${system};
          };
        }
      );
    };
}

{
  description = "Scratchpad Rust development environment and Linux package";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
    crane.url = "github:ipetkov/crane/47b6b27ed9a3a9181415e4367d0c30ab2a0e0250";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    {
      nixpkgs,
      crane,
      rust-overlay,
      ...
    }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs {
        inherit system;
        overlays = [ rust-overlay.overlays.default ];
      };
      lib = pkgs.lib;

      # One toolchain pin shared by Nix, rustup and CI: rust-toolchain.toml.
      rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
      llvmTools = "${rustToolchain}/lib/rustlib/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/bin";

      nativeBuildInputs = with pkgs; [
        actionlint
        cargo-audit
        cargo-hack
        cargo-llvm-cov
        pkg-config
        rustToolchain
        shellcheck
        stdenv.cc
      ];

      buildInputs = with pkgs; [
        atk
        cairo
        dbus
        egl-wayland
        fontconfig
        freetype
        gdk-pixbuf
        glib
        gtk3
        libGL
        libglvnd
        libxkbcommon
        mesa
        pango
        vulkan-loader
        wayland
        wayland-protocols
        libx11
        libxcursor
        libxext
        libxi
        libxrandr
      ];

      runtimeLibraryPath = lib.makeLibraryPath buildInputs;

      scratchpadDesktopEntry = pkgs.writeText "scratchpad.desktop" ''
        [Desktop Entry]
        Type=Application
        Name=Scratchpad
        Comment=Plain-text scratch workspace
        Exec=scratchpad %F
        Icon=scratchpad
        Terminal=false
        Categories=Utility;TextEditor;
        MimeType=text/plain;
        StartupWMClass=scratchpad
      '';

      craneLib = (crane.mkLib pkgs).overrideToolchain (_: rustToolchain);
      scratchpadArgs = {
        pname = "scratchpad";
        version = "0.5.0";
        src = lib.fileset.toSource {
          root = ./.;
          fileset = lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./build.rs
            ./src
            # Nested lock files are developer artifacts; Cargo uses the root lock.
            (lib.fileset.difference ./crates (
              lib.fileset.fileFilter (file: file.name == "Cargo.lock") ./crates
            ))
            ./fonts
            ./tests
            ./benches
            ./examples
          ];
        };
        cargoVendorDir = craneLib.vendorCargoDeps { cargoLock = ./Cargo.lock; };
        cargoExtraArgs = "--locked --offline";
        cargoBuildExtraArgs = "--bin scratchpad";
        cargoTestExtraArgs = "--lib --bin scratchpad";
        nativeBuildInputs = with pkgs; [
          makeWrapper
          pkg-config
        ];
        inherit buildInputs;
        strictDeps = true;
      };
      scratchpadArtifacts = craneLib.buildDepsOnly (
        scratchpadArgs
        // {
          cargoTestExtraArgs = "--lib --bin scratchpad --no-run";
        }
      );
      scratchpad = craneLib.buildPackage (
        scratchpadArgs
        // {
          cargoArtifacts = scratchpadArtifacts;
          passthru.rebuildCache = [
            scratchpadArtifacts
            scratchpadArgs.cargoVendorDir
          ];

          postInstall = ''
            install -Dm644 ${scratchpadDesktopEntry} \
              $out/share/applications/scratchpad.desktop
            install -Dm644 ${./assets/Scratchpad.svg} \
              $out/share/icons/hicolor/scalable/apps/scratchpad.svg
            install -Dm644 ${./docs/user-manual.md} \
              $out/share/doc/scratchpad/user-manual.md

            wrapProgram $out/bin/scratchpad \
              --prefix LD_LIBRARY_PATH : ${runtimeLibraryPath}
          '';

          meta = {
            description = "Scratchpad text workspace";
            mainProgram = "scratchpad";
            platforms = lib.platforms.linux;
          };
        }
      );

      scratchpad-hyprland = pkgs.stdenvNoCC.mkDerivation {
        pname = "scratchpad-hyprland";
        inherit (scratchpad) version;
        dontUnpack = true;
        nativeBuildInputs = [ pkgs.makeWrapper ];

        installPhase = ''
          mkdir -p $out/bin
          makeWrapper ${scratchpad}/bin/scratchpad $out/bin/scratchpad \
            --set WINIT_UNIX_BACKEND wayland \
            --set SCRATCHPAD_PLATFORM_PROFILE hyprland
          ln -s ${scratchpad}/share $out/share
        '';

        meta = scratchpad.meta // {
          description = "Scratchpad wrapped for Hyprland/Wayland";
          mainProgram = "scratchpad";
        };
      };

      scratchpadHomeManagerModule = import ./packaging/nix/home-manager.nix {
        inherit scratchpad scratchpad-hyprland;
      };
    in
    {
      packages.${system} = {
        default = scratchpad;
        scratchpad = scratchpad;
        scratchpad-hyprland = scratchpad-hyprland;
      };

      apps.${system} = {
        default = {
          type = "app";
          program = "${scratchpad}/bin/scratchpad";
          meta = scratchpad.meta;
        };
        scratchpad-hyprland = {
          type = "app";
          program = "${scratchpad-hyprland}/bin/scratchpad";
          meta = scratchpad-hyprland.meta;
        };
      };

      checks.${system} = {
        scratchpad = scratchpad;
      };

      homeManagerModules = {
        default = scratchpadHomeManagerModule;
        scratchpad = scratchpadHomeManagerModule;
      };

      devShells.${system}.default = pkgs.mkShell {
        packages = nativeBuildInputs ++ buildInputs ++ [ pkgs.git pkgs.python3 ];

        LD_LIBRARY_PATH = runtimeLibraryPath;
        LLVM_COV = "${llvmTools}/llvm-cov";
        LLVM_PROFDATA = "${llvmTools}/llvm-profdata";

        shellHook = ''
          echo "Scratchpad dev shell"
          echo "Try: cargo check"
        '';
      };
    };
}

{
  description = "Kindle Oasis 3 (KOA3) 上的自制软件";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { nixpkgs, fenix, ... }:
    let
      systems = [
        "aarch64-darwin"
        "x86_64-darwin"
        "aarch64-linux"
        "x86_64-linux"
      ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system} fenix.packages.${system});
      # kindle 命令排版和下载用到的外部命令（apps/kindle/src/render.rs、web.rs）。devShell 和打包共用这一份
      renderTools = pkgs: [
        pkgs.typst
        pkgs.pandoc
        pkgs.imagemagick
        pkgs.qpdf
        pkgs.curl
        pkgs.python3Packages.trafilatura
      ];
    in
    {
      devShells = forAll (
        pkgs: fx: {
          default = pkgs.mkShell {
            packages = [
              (fx.combine [
                fx.stable.cargo
                fx.stable.rustc
                fx.stable.clippy
                fx.stable.rustfmt
                fx.stable.rust-src
                # 设备是 armhf + glibc 2.20；用静态 musl 避开 glibc 版本问题。
                # 链接用 rust-lld + Rust 自带的 musl crt（见 .cargo/config.toml）。
                # 不用 cargo-zigbuild：它要往 zig 的库目录写文件，而 Nix store 是只读的。
                fx.targets.armv7-unknown-linux-musleabihf.stable.rust-std
              ])
              pkgs.shellcheck
              # 只用 zig cc 编译 tools/kaf（要链接设备的 glibc 2.20）；Rust 仍用 rust-lld + musl
              pkgs.zig
              pkgs.llvm # llvm-readelf：build-kaf.sh 检查二进制引用的 glibc 符号
            ]
            ++ renderTools pkgs;
          };
        }
      );

      # Mac 端命令：nix profile add git+https://github.com/wuwe1/kindle#kindle
      packages = forAll (
        pkgs: _:
        let
          lib = pkgs.lib;
        in
        {
          kindle = pkgs.rustPlatform.buildRustPackage {
            pname = "kindle";
            version = "0.1.0";
            src = lib.fileset.toSource {
              root = ./.;
              fileset = lib.fileset.unions [
                ./Cargo.toml
                ./Cargo.lock
                ./apps
                ./crates
              ];
            };
            cargoLock.lockFile = ./Cargo.lock;
            cargoBuildFlags = [ "-p" "kindle" ];
            cargoTestFlags = [ "-p" "kindle" "-p" "kindle-api" ];
            nativeBuildInputs = [ pkgs.makeWrapper ];
            # 排版用到的外部命令和字体。静态字体：可变字体版本在 typst 里取不到粗体；
            # emoji 用黑白的 Noto Emoji，墨水屏上比彩色清楚；Source Sans 3 给英文文档用（见 share/kindle.typ）
            postInstall = ''
              wrapProgram $out/bin/kindle \
                --prefix PATH : ${lib.makeBinPath (renderTools pkgs)} \
                --set-default TYPST_FONT_PATHS "${pkgs.source-sans}/share/fonts:${pkgs.noto-fonts-cjk-sans-static}/share/fonts:${pkgs.jetbrains-mono}/share/fonts:${pkgs.noto-fonts-monochrome-emoji}/share/fonts"
            '';
            meta.mainProgram = "kindle";
          };
        }
      );
    };
}

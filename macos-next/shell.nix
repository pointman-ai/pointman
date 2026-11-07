# Linux dev shell for Pointman Next (GPUI): `nix-shell` in macos-next/.
# Rust comes from nixpkgs (the repo pins 1.98; nixpkgs is on the same line).
{ pkgs ? import <nixpkgs> { } }:
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ rustc cargo clippy rustfmt pkg-config cmake clang mold protobuf ];
  buildInputs = with pkgs; [
    wayland wayland-protocols libxkbcommon libxcb libx11 libxcursor libxi libxrandr
    vulkan-loader vulkan-headers fontconfig freetype openssl alsa-lib libGL zlib
    dbus
  ];
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
    wayland libxkbcommon libxcb libx11 libxcursor libxi libxrandr vulkan-loader libGL fontconfig
  ]);
  LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
}

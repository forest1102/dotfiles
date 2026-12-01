# ルートの Cargo workspace のソース。cargo は、ビルドしない member の Cargo.toml やソースも
# 読むため、crate を 1 つずつ切り出さず、workspace に必要なファイルだけ（README や modules などは除く）を入れる。
{ lib }:
{
  # workspace の外から、ビルドやテストが読むファイル
  extra ? [ ],
}:
lib.fileset.toSource {
  root = ../.;
  fileset =
    lib.fileset.difference
      (lib.fileset.unions (
        [
          ../Cargo.toml
          ../Cargo.lock
          ../packages
        ]
        ++ extra
      ))
      (
        lib.fileset.unions (
          lib.mapAttrsToList (name: _: lib.fileset.maybeMissing (../packages + "/${name}/target")) (
            builtins.readDir ../packages
          )
        )
      );
}

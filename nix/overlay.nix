# rust-tops overlay: cargo-tops and the table of the laws its `laws` layer
# judges (PROTOCOL.md §3.1).
final: _prev: {
  cargo-tops = final.callPackage ./cargo-tops.nix { };
  rust-tops-laws = final.callPackage ./rust-tops-laws.nix { };
}

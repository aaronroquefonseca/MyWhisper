{
  # Lets people use github:aaronroquefonseca/MyWhisper without a folder in the
  # address. The package itself is in apps/linux/packaging/nixos.
  description = "MyWhisper voice dictation";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = inputs: (import ./apps/linux/packaging/nixos/flake.nix).outputs inputs;
}

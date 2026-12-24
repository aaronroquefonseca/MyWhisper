{ pkgs, mywhisper, module }:
let
  # The published engine, exactly as the app downloads it.
  engine = pkgs.runCommand "transcribe-native-0.6.0" {
    src = pkgs.fetchurl {
      url = "https://github.com/handy-computer/transcribe.cpp/releases/download/v0.6.0/transcribe-native-0.6.0-linux-x86_64-cpu-vulkan.tar.gz";
      sha256 = "6c5825c73f98f7413c66450fabb31e9c3213434f9491356aa78e09ea8964da6d";
    };
  } ''
    mkdir $out
    tar -xzf $src --strip-components=1 -C $out
    test -f $out/libtranscribe.so
  '';
  # Asks the app's engine process to load a model that does not exist: it
  # can only complain about the model once the engine itself has loaded.
  probe = pkgs.writeScript "probe-engine" ''
    #!${pkgs.python3}/bin/python3
    import json, socket, struct, subprocess
    ours, theirs = socket.socketpair()
    worker = subprocess.Popen(["mywhisper", "--engine-worker"], stdin=theirs)
    theirs.close()
    load = json.dumps({"Load": {"library": "${engine}", "model": "/nonexistent"}}).encode()
    ours.sendall(struct.pack("=II", len(load), 0) + load)
    header, body = struct.unpack("=II", ours.recv(8, socket.MSG_WAITALL))
    print(ours.recv(header, socket.MSG_WAITALL).decode())
    ours.close()
    worker.wait(timeout=20)
  '';
in pkgs.testers.runNixOSTest {
  name = "mywhisper-downloaded-loader";
  nodes.desktop = { ... }: {
    imports = [ module ];
    services.mywhisper = { enable = true; package = mywhisper; };
    users.users.audit = {
      isNormalUser = true;
      uid = 1000;
      password = "disposable-audit";
    };
    virtualisation.memorySize = 1024;
  };
  testScript = ''
    start_all()
    desktop.wait_for_unit("multi-user.target")
    output = desktop.succeed("su - audit -c ${probe}")
    assert "load the model" in output, output
  '';
}

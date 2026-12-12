# Pointman's Homebrew formula (MB-1117), for pointman-ai/homebrew-tap: the release workflow
# (.github/workflows/local-release.yml) fills in the version and each build's sha256.
class Pointman < Formula
  desc "Board where you and your agents work, on your own machine"
  homepage "https://github.com/pointman-ai/pointman"
  version "@VERSION@"
  license "Apache-2.0"

  on_macos do
    on_arm do
      url "https://github.com/pointman-ai/pointman-releases/releases/download/pointman-@VERSION@/pointman-@VERSION@-macos-arm64.tar.gz"
      sha256 "@SHA256_MACOS_ARM64@"
    end
  end
  on_linux do
    on_intel do
      url "https://github.com/pointman-ai/pointman-releases/releases/download/pointman-@VERSION@/pointman-@VERSION@-linux-x86_64.tar.gz"
      sha256 "@SHA256_LINUX_X86_64@"
    end
  end

  def install
    bin.install "pointman"
  end

  def caveats
    <<~EOS
      Start a board on this machine, with its node (both start again at login):
        mkdir -p ~/pointman && pointman up --root ~/pointman
      The node runs from ~/.local/bin/pointman-node, which `up` copies from this formula's
      pointman: `brew upgrade pointman` doesn't move it on yet.
    EOS
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/pointman --version")
  end
end

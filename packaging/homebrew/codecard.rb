class Codecard < Formula
  desc "Pure-Rust AI-native declarative code card and code animation engine"
  homepage "https://github.com/yuxuetr/code-card"
  version "0.8.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "ce11ef1158682ed43d3831074922ee1a6d3109b9cbf87abe857a879db90c4ab4"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "a4bce1318b74fa5db0e5407549a54d01582b1875841cd6a43890e8b03fc4d0d8"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "5c05b8ad4d61f76ec7b570c59a9b5d58e5b25bc4c1df481dc32e4c496a08a033"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "eff8943b5ab8962583dc8b8c4e2a7b31337f8e06c42822bc9cbfcd2d58793feb"
    end
  end

  def install
    bin.install "codecard"
    pkgshare.install "skill-codecard" if File.directory?("skill-codecard")
  end

  test do
    output = shell_output("#{bin}/codecard info --json")
    assert_match "\"ir_version\": \"0.1\"", output
    assert_match "\"pure_rust_regex\": true", output
  end
end

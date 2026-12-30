class Codecard < Formula
  desc "Pure-Rust AI-native declarative code card and code animation engine"
  homepage "https://github.com/yuxuetr/code-card"
  version "0.5.4"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "4d7a62c90aa7f4258f75331e0ed239fe8fd9f285bd704e7b295739490eb4a278"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "9fd970a0ec21ea538f00d36bb52d1506150d26ad8671fd28d24094f499f44ce3"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "1abc0bac4f8c3d397ad81f541e305b57491598564f461313ddf2b19e806dedcd"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "5a30155feb65180f0da7218cb76bf218e5aa135f637e068a73ba9857c614f1c8"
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

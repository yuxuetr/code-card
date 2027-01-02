class Codecard < Formula
  desc "Pure-Rust AI-native declarative code card and code animation engine"
  homepage "https://github.com/codecard-rs/codecard"
  version "1.0.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "dc903e2684da9f1857a1c51d0344d8e8990c7f03d8307ee59b090e0f1e5bc17c"
    end
    on_intel do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "0649180f28c39ae64533669fe4e7a68706c683f1469885cf06f8929d6da83b8a"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "65f78523e71e273ff7328dbdf8856a6c6679380268cddf4f6d3f94fe22b790bd"
    end
    on_intel do
      url "https://github.com/codecard-rs/codecard/releases/download/v#{version}/codecard-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "49f00339a2c52c1e4e704f83187d98dc3f835d1a1ea4679b9d1def4a31027bdb"
    end
  end

  def install
    bin.install "codecard"
    pkgshare.install "skill-codecard" if File.directory?("skill-codecard")
  end

  test do
    output = shell_output("#{bin}/codecard info --json")
    assert_match "\"ir_version\": \"1.0\"", output
    assert_match "\"pure_rust_regex\": true", output
  end
end

class Codecard < Formula
  desc "Pure-Rust AI-native declarative code card and code animation engine"
  homepage "https://github.com/yuxuetr/code-card"
  version "0.5.1"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "c00777e043aeddd8b61a377c7793940877991b8738d523e41d323266bb774a60"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "6f16cdc81ee020d4b26fcaa5414922231c420fe9e3f81c8af751f39c81b68509"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "fc8d65b81606982a141fdbc2d4d18010cb88e3569d763e8ac026e0565b8d1c97"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "1a6e3de89df6cdc3b7732450e587dcdd29b7ec883bfce8f9f81b44f202285405"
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

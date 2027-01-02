class Codecard < Formula
  desc "Pure-Rust AI-native declarative code card and code animation engine"
  homepage "https://github.com/yuxuetr/code-card"
  version "1.0.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "526c47d78ecdad97ad3bcfc2aa4a7a9012272aba229fd5b649deb7988a452655"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "d3ccc039778c141c4d45ffc1ae8c6c3c69f21013804322f3b0387165f3a4c047"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "0b29dec29f3f41003619e36d87cba23ce7f134d234fbbda7649272ac5aea689b"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "47ece382f69c6dbe2997730a7b25a92b51aaf6c51520eae47b78fe8a599ffc80"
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

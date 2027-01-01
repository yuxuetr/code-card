class Codecard < Formula
  desc "Pure-Rust AI-native declarative code card and code animation engine"
  homepage "https://github.com/yuxuetr/code-card"
  version "0.6.0"
  license "MIT"

  on_macos do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "38198a2f0e861c7ab66d738c3e69227e150045ddadb82a97b5ffc66f04e939f2"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "f16bf793bbae71eb589ce37d50115f553e6bb2deb8e7f4135bce95fba7a4f658"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "5e321c3f7917e86d5bb6a704f76a66d75990f38b6fb9463eb055c9729502f54d"
    end
    on_intel do
      url "https://github.com/yuxuetr/code-card/releases/download/v#{version}/codecard-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "26ce406bd8ea6f99aeb8346ec1addc7682957c96ed6513c45bd4fe98396b0b6d"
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

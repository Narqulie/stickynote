class Stickynote < Formula
  desc "Terminal-based sticky notes board with markdown, tags, and mouse support"
  homepage "https://github.com/Narqulie/stickynote"
  url "https://github.com/Narqulie/stickynote/archive/refs/tags/v0.3.2.tar.gz"
  sha256 "ca7ff3021fd39495c31d0e867a292308c3cd83e61ebc8ab23aba760dac6cb80f"
  license "MIT"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
  end

  test do
    assert_match "stickynote #{version}", shell_output("#{bin}/stickynote --version")
  end
end

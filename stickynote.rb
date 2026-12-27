class Stickynote < Formula
  desc "Terminal-based sticky notes board with markdown, tags, and mouse support"
  homepage "https://github.com/Narqulie/stickynote"
  url "https://github.com/Narqulie/stickynote/archive/refs/tags/v0.3.1.tar.gz"
  sha256 "8bc933d2fe73a9b28f7418217b14619178f2b7eabf10883e92fad0c034f817eb"
  license "MIT"

  depends_on "rust" => :build

  def install
    system "cargo", "install", *std_cargo_args
  end

  test do
    assert_match "stickynote #{version}", shell_output("#{bin}/stickynote --version")
  end
end

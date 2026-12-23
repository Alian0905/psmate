cask "psmate" do
  version "0.1.0"
  sha256 :no_check

  url "https://github.com/Alian0905/psmate/releases/download/v#{version}/PSMate_#{version}_aarch64.dmg"
  name "PSMate"
  desc "Menu bar utility that discovers and manages local dev services started by AI, IDE, or terminal"
  homepage "https://github.com/Alian0905/psmate"

  app "PSMate.app"
  binary "#{appdir}/PSMate.app/Contents/MacOS/psmate", target: "psmate"
  binary "#{appdir}/PSMate.app/Contents/MacOS/psmate-daemon", target: "psmate-daemon"

  zap trash: [
    "~/Library/Application Support/PSMate",
    "~/Library/Logs/PSMate",
  ]
end

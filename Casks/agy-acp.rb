cask "agy-acp" do
  version "5.0.8"
  sha256 :no_check

  name "Agy ACP"
  desc "Local AI gateway driven by the official agy acp"
  homepage "https://github.com/saltedFishAzhen/agy-acp"

  on_macos do
    arch intel: "x64", arm: "aarch64"

    url "https://github.com/saltedFishAzhen/agy-acp/releases/download/v#{version}/Agy.ACP_#{version}_#{arch}.dmg"

    app "Agy ACP.app"
    binary "#{appdir}/Agy ACP.app/Contents/MacOS/agy-acp"

    postflight_steps do
      run "/usr/bin/xattr",
          args:         ["-rd", "com.apple.quarantine", "{{appdir}}/Agy ACP.app"],
          must_succeed: false
    end

    zap trash: [
      "~/Library/Application Support/com.saltedfishazhen.agy-acp",
      "~/Library/Caches/com.saltedfishazhen.agy-acp",
      "~/Library/Preferences/com.saltedfishazhen.agy-acp.plist",
      "~/Library/Saved Application State/com.saltedfishazhen.agy-acp.savedState",
    ]
  end

  on_linux do
    arch arm: "aarch64", intel: "amd64"

    url "https://github.com/saltedFishAzhen/agy-acp/releases/download/v#{version}/Agy.ACP_#{version}_#{arch}.AppImage"
    binary "Agy.ACP_#{version}_#{arch}.AppImage", target: "agy-acp"

    preflight_steps do
      set_permissions "Agy.ACP_{{version}}_{{arch}}.AppImage", "0755"
    end
  end
end

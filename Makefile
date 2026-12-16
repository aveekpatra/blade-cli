.PHONY: test cli app snapshot run install-cli release bench clean

test:
	cargo test --workspace

cli:
	cargo build --release -p blade
	swiftc -O -parse-as-library helper/blade-see.swift -o target/release/blade-see

app: cli
	cd app && xcodegen generate
	xcodebuild -project app/Blade.xcodeproj -scheme Blade -configuration Debug -derivedDataPath build build -quiet

run: app
	open build/Build/Products/Debug/Blade.app

snapshot: app
	BLADE_DEMO=1 BLADE_SNAPSHOT=$(CURDIR)/build/snapshot.png build/Build/Products/Debug/Blade.app/Contents/MacOS/Blade

# A Release build of the app, zipped for GitHub with its SHA-256, and the
# signed update file. install.sh checks the zip against SHA256SUMS; blade
# update checks it against update-macos-arm64.json. Signing needs the key in
# ~/.config/blade/update-key or BLADE_UPDATE_KEY. Upload all three files.
release: cli
	scripts/versions.zsh
	cd app && xcodegen generate
	xcodebuild -project app/Blade.xcodeproj -scheme Blade -configuration Release -derivedDataPath build build -quiet
	rm -rf dist && mkdir -p dist
	ditto -c -k --keepParent build/Build/Products/Release/Blade.app dist/Blade-macos-arm64.zip
	cd dist && shasum -a 256 Blade-macos-arm64.zip > SHA256SUMS
	target/release/blade release sign dist/Blade-macos-arm64.zip --version "$$(scripts/versions.zsh)" > dist/update-macos-arm64.json

# Times the CLI against the speed targets in docs/spec/07-media.md, with its
# own engine in a scratch home. make bench VIDEO=path/to/recording.mp4
bench: cli
	scripts/bench.zsh "$(VIDEO)" $(CURDIR)/target/release/blade $(EXPORT)

install-cli: cli
	mkdir -p $(HOME)/.local/bin
	ln -sf $(CURDIR)/target/release/blade $(HOME)/.local/bin/blade

clean:
	cargo clean
	rm -rf build dist app/Blade.xcodeproj

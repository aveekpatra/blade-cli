.PHONY: test cli app snapshot run install-cli release clean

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

# A Release build of the app, zipped for GitHub with its SHA-256. install.sh
# downloads the zip and checks it against SHA256SUMS.
release: cli
	cd app && xcodegen generate
	xcodebuild -project app/Blade.xcodeproj -scheme Blade -configuration Release -derivedDataPath build build -quiet
	rm -rf dist && mkdir -p dist
	ditto -c -k --keepParent build/Build/Products/Release/Blade.app dist/Blade-macos-arm64.zip
	cd dist && shasum -a 256 Blade-macos-arm64.zip > SHA256SUMS

install-cli: cli
	mkdir -p $(HOME)/.local/bin
	ln -sf $(CURDIR)/target/release/blade $(HOME)/.local/bin/blade

clean:
	cargo clean
	rm -rf build dist app/Blade.xcodeproj

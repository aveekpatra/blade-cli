.PHONY: test cli app snapshot run install-cli clean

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

install-cli: cli
	mkdir -p $(HOME)/.local/bin
	ln -sf $(CURDIR)/target/release/blade $(HOME)/.local/bin/blade

clean:
	cargo clean
	rm -rf build app/Blade.xcodeproj

.PHONY: test cli app snapshot run install-cli clean

test:
	cargo test --workspace

cli:
	cargo build --release -p scrub

app: cli
	cd app && xcodegen generate
	xcodebuild -project app/Scrub.xcodeproj -scheme Scrub -configuration Debug -derivedDataPath build build -quiet

run: app
	open build/Build/Products/Debug/Scrub.app

snapshot: app
	SCRUB_DEMO=1 SCRUB_SNAPSHOT=$(CURDIR)/build/snapshot.png build/Build/Products/Debug/Scrub.app/Contents/MacOS/Scrub

install-cli: cli
	mkdir -p $(HOME)/.local/bin
	ln -sf $(CURDIR)/target/release/scrub $(HOME)/.local/bin/scrub

clean:
	cargo clean
	rm -rf build app/Scrub.xcodeproj

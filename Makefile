# open-bitdo build and packaging entry points.
VERSION ?= $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ARCH    ?= $(shell uname -m)
NFPM_ARCH ?= $(if $(filter x86_64,$(ARCH)),amd64,$(if $(filter aarch64,$(ARCH)),arm64,$(ARCH)))
APPID   := io.github.ranieryfialho.OpenBitDo
PREFIX  ?= /usr/local
DESTDIR ?=
# Use a local nfpm if present, otherwise the official container image.
NFPM    ?= $(shell command -v nfpm 2>/dev/null || echo "podman run --rm -e VERSION -e NFPM_ARCH -v '$(CURDIR)':/src:Z -w /src docker.io/goreleaser/nfpm")

.PHONY: build release run test lint fmt install uninstall deb rpm arch apk packages appimage tarball flatpak dist clean

build:
	cargo build --workspace
release:
	cargo build --release --workspace
run:
	cargo run -p open-bitdo
test:
	cargo test --workspace
lint:
	cargo fmt --all --check
	cargo clippy --workspace --all-targets -- -D warnings
fmt:
	cargo fmt --all

install:
	install -Dm755 target/release/open-bitdo $(DESTDIR)$(PREFIX)/bin/open-bitdo
	install -Dm755 target/release/o8          $(DESTDIR)$(PREFIX)/bin/o8
	install -Dm644 packaging/desktop/$(APPID).desktop      $(DESTDIR)$(PREFIX)/share/applications/$(APPID).desktop
	install -Dm644 packaging/desktop/$(APPID).metainfo.xml $(DESTDIR)$(PREFIX)/share/metainfo/$(APPID).metainfo.xml
	install -Dm644 packaging/icons/$(APPID).svg            $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(APPID).svg
	install -Dm644 packaging/udev/60-open-bitdo.rules     $(DESTDIR)$(if $(filter /usr,$(PREFIX)),/usr/lib,/etc)/udev/rules.d/60-open-bitdo.rules
	install -Dm644 LICENSE $(DESTDIR)$(PREFIX)/share/licenses/open-bitdo/LICENSE

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/open-bitdo $(DESTDIR)$(PREFIX)/bin/o8 \
	  $(DESTDIR)$(PREFIX)/share/applications/$(APPID).desktop \
	  $(DESTDIR)$(PREFIX)/share/metainfo/$(APPID).metainfo.xml \
	  $(DESTDIR)$(PREFIX)/share/icons/hicolor/scalable/apps/$(APPID).svg \
	  $(DESTDIR)/etc/udev/rules.d/60-open-bitdo.rules
	rm -rf $(DESTDIR)$(PREFIX)/share/licenses/open-bitdo

deb rpm apk: release
	mkdir -p dist
	VERSION=$(VERSION) NFPM_ARCH=$(NFPM_ARCH) $(NFPM) package -f packaging/nfpm.yaml -p $@ -t dist/
arch: release
	mkdir -p dist
	VERSION=$(VERSION) NFPM_ARCH=$(NFPM_ARCH) $(NFPM) package -f packaging/nfpm.yaml -p archlinux -t dist/
packages: deb rpm arch apk

appimage: release
	VERSION=$(VERSION) ARCH=$(ARCH) packaging/appimage/build-appimage.sh

tarball: release
	rm -rf dist/stage && mkdir -p dist
	$(MAKE) install DESTDIR=dist/stage/open-bitdo-$(VERSION) PREFIX=/usr
	tar -C dist/stage -czf dist/open-bitdo-$(VERSION)-$(ARCH).tar.gz open-bitdo-$(VERSION)
	rm -rf dist/stage

flatpak:
	flatpak-builder --user --install --force-clean --install-deps-from=flathub build-flatpak packaging/flatpak/$(APPID).yml

dist: packages appimage tarball

clean:
	cargo clean
	rm -rf dist packaging/appimage/AppDir build-flatpak .flatpak-builder repo

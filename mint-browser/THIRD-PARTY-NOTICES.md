# Third-party software notices

## uBlock Origin Lite (uBOL)

MINT Browser bundles the unmodified Chromium MV3 build of uBlock Origin Lite from Raymond Hill / the uBlock Origin project. The upstream version is pinned in `third_party/ubol-version.txt`.

- Upstream project: https://github.com/uBlockOrigin/uBOL-home
- Upstream license: GNU General Public License version 3.0 (GPL-3.0)
- Corresponding source: shipped in the installer as `licenses/uBOL-source.tar.gz`
- Build method: `scripts/build-ubol.sh`, using the upstream tag and its pinned Git submodules

The MINT launcher and MINT Tools remain under the MIT license. The bundled uBlock Origin Lite component is separately licensed under GPL-3.0; its license and source are shipped separately.

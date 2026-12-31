# サードパーティライセンス一覧(フロントエンドnpm依存)

本ファイルは `apps/fetchtrove-web-ui`(React製フロントエンド、`fetchtrove-web` バイナリに埋め込んで配布される)のnpm依存パッケージのライセンス一覧である。`license-checker` の出力を元に生成した。

- 生成コマンド: `scripts/update-third-party-licenses.sh`(内部で `npx license-checker --json` / `--production --json` を実行)
- 「配布物に含まれる依存」は `npm run build` が生成する `dist`(=配布バイナリに埋め込まれるフロントエンド資産)に実際にバンドルされうるパッケージ(`package.json` の `dependencies`)。
- 「ビルド時のみ使用する依存」はビルド・テスト・Lintにのみ使用され、配布物には含まれない(`devDependencies`)。

## 配布物に含まれる依存

| package | license | repository |
|---|---|---|
| cookie@1.1.1 | MIT | https://github.com/jshttp/cookie |
| lucide-react@1.40.0 | ISC | https://github.com/lucide-icons/lucide |
| react-dom@19.2.8 | MIT | https://github.com/react/react |
| react-router-dom@7.18.3 | MIT | https://github.com/remix-run/react-router |
| react-router@7.18.3 | MIT | https://github.com/remix-run/react-router |
| react-window@2.3.0 | MIT | https://github.com/bvaughn/react-window |
| react@19.2.8 | MIT | https://github.com/react/react |
| scheduler@0.27.0 | MIT | https://github.com/facebook/react |
| set-cookie-parser@2.7.2 | MIT | https://github.com/nfriedly/set-cookie-parser |

## 配布物に含まれる依存のライセンス全文

### cookie@1.1.1(MIT)

```
(The MIT License)

Copyright (c) 2012-2014 Roman Shtylman <shtylman@gmail.com>
Copyright (c) 2015 Douglas Christopher Wilson <doug@somethingdoug.com>

Permission is hereby granted, free of charge, to any person obtaining
a copy of this software and associated documentation files (the
'Software'), to deal in the Software without restriction, including
without limitation the rights to use, copy, modify, merge, publish,
distribute, sublicense, and/or sell copies of the Software, and to
permit persons to whom the Software is furnished to do so, subject to
the following conditions:

The above copyright notice and this permission notice shall be
included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED 'AS IS', WITHOUT WARRANTY OF ANY KIND,
EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF
MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT,
TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
```

### lucide-react@1.40.0(ISC)

```
ISC License

Copyright (c) 2026 Lucide Icons and Contributors

Permission to use, copy, modify, and/or distribute this software for any
purpose with or without fee is hereby granted, provided that the above
copyright notice and this permission notice appear in all copies.

THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

---

The following Lucide icons are derived from the Feather project:

airplay, alert-circle, alert-octagon, alert-triangle, aperture, arrow-down-circle, arrow-down-left, arrow-down-right, arrow-down, arrow-left-circle, arrow-left, arrow-right-circle, arrow-right, arrow-up-circle, arrow-up-left, arrow-up-right, arrow-up, at-sign, calendar, cast, check, chevron-down, chevron-left, chevron-right, chevron-up, chevrons-down, chevrons-left, chevrons-right, chevrons-up, circle, clipboard, clock, code, columns, command, compass, corner-down-left, corner-down-right, corner-left-down, corner-left-up, corner-right-down, corner-right-up, corner-up-left, corner-up-right, crosshair, database, divide-circle, divide-square, dollar-sign, download, external-link, feather, frown, hash, headphones, help-circle, info, italic, key, layout, life-buoy, link-2, link, loader, lock, log-in, log-out, maximize, meh, minimize, minimize-2, minus-circle, minus-square, minus, monitor, moon, more-horizontal, more-vertical, move, music, navigation-2, navigation, octagon, pause-circle, percent, plus-circle, plus-square, plus, power, radio, rss, search, server, share, shopping-bag, sidebar, smartphone, smile, square, table-2, tablet, target, terminal, trash-2, trash, triangle, tv, type, upload, x-circle, x-octagon, x-square, x, zoom-in, zoom-out

The MIT License (MIT) (for the icons listed above)

Copyright (c) 2013-present Cole Bemis

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### react-dom@19.2.8(MIT)

```
MIT License

Copyright (c) Meta Platforms, Inc. and affiliates.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### react-router-dom@7.18.3(MIT)

```
MIT License

Copyright (c) React Training LLC 2015-2019
Copyright (c) Remix Software Inc. 2020-2021
Copyright (c) Shopify Inc. 2022-2023

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### react-router@7.18.3(MIT)

```
MIT License

Copyright (c) React Training LLC 2015-2019
Copyright (c) Remix Software Inc. 2020-2021
Copyright (c) Shopify Inc. 2022-2023

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### react-window@2.3.0(MIT)

```
The MIT License (MIT)

Copyright (c) 2018 Brian Vaughn

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### react@19.2.8(MIT)

```
MIT License

Copyright (c) Meta Platforms, Inc. and affiliates.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### scheduler@0.27.0(MIT)

```
MIT License

Copyright (c) Meta Platforms, Inc. and affiliates.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### set-cookie-parser@2.7.2(MIT)

```
The MIT License (MIT)

Copyright (c) 2015 Nathan Friedly <nathan@nfriedly.com> (http://nfriedly.com/)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE.
```

## ビルド時のみ使用する依存(配布物には含まれない)

### MIT(375件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| @apideck/better-ajv-errors@0.3.7 | https://github.com/apideck-libraries/better-ajv-errors |
| @asamuzakjp/css-color@5.1.11 | https://github.com/asamuzaK/cssColor |
| @asamuzakjp/dom-selector@7.1.1 | https://github.com/asamuzaK/domSelector |
| @asamuzakjp/generational-cache@1.0.1 | https://github.com/asamuzaK/generationalCache |
| @asamuzakjp/nwsapi@2.3.9 | https://github.com/dperini/nwsapi |
| @babel/code-frame@7.29.7 | https://github.com/babel/babel |
| @babel/compat-data@7.29.7 | https://github.com/babel/babel |
| @babel/core@7.29.7 | https://github.com/babel/babel |
| @babel/generator@7.29.8 | https://github.com/babel/babel |
| @babel/helper-annotate-as-pure@7.29.7 | https://github.com/babel/babel |
| @babel/helper-compilation-targets@7.29.7 | https://github.com/babel/babel |
| @babel/helper-create-class-features-plugin@7.29.7 | https://github.com/babel/babel |
| @babel/helper-create-regexp-features-plugin@7.29.7 | https://github.com/babel/babel |
| @babel/helper-define-polyfill-provider@0.6.8 | https://github.com/babel/babel-polyfills |
| @babel/helper-globals@7.29.7 | https://github.com/babel/babel |
| @babel/helper-member-expression-to-functions@7.29.7 | https://github.com/babel/babel |
| @babel/helper-module-imports@7.29.7 | https://github.com/babel/babel |
| @babel/helper-module-transforms@7.29.7 | https://github.com/babel/babel |
| @babel/helper-optimise-call-expression@7.29.7 | https://github.com/babel/babel |
| @babel/helper-plugin-utils@7.29.7 | https://github.com/babel/babel |
| @babel/helper-remap-async-to-generator@7.29.7 | https://github.com/babel/babel |
| @babel/helper-replace-supers@7.29.7 | https://github.com/babel/babel |
| @babel/helper-skip-transparent-expression-wrappers@7.29.7 | https://github.com/babel/babel |
| @babel/helper-string-parser@7.29.7 | https://github.com/babel/babel |
| @babel/helper-validator-identifier@7.29.7 | https://github.com/babel/babel |
| @babel/helper-validator-option@7.29.7 | https://github.com/babel/babel |
| @babel/helper-wrap-function@7.29.7 | https://github.com/babel/babel |
| @babel/helpers@7.29.7 | https://github.com/babel/babel |
| @babel/parser@7.29.8 | https://github.com/babel/babel |
| @babel/plugin-bugfix-firefox-class-in-computed-class-key@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-bugfix-safari-class-field-initializer-scope@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-bugfix-safari-id-destructuring-collision-in-function-expression@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-bugfix-safari-rest-destructuring-rhs-array@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-bugfix-v8-spread-parameters-in-optional-chaining@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-bugfix-v8-static-class-fields-redefine-readonly@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-proposal-private-property-in-object@7.21.0-placeholder-for-preset-env.2 | https://github.com/babel/babel-plugin-proposal-private-property-in-object |
| @babel/plugin-syntax-import-assertions@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-syntax-import-attributes@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-syntax-unicode-sets-regex@7.18.6 | https://github.com/babel/babel |
| @babel/plugin-transform-arrow-functions@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-async-generator-functions@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-async-to-generator@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-block-scoped-functions@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-block-scoping@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-class-properties@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-class-static-block@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-classes@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-computed-properties@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-destructuring@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-dotall-regex@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-duplicate-keys@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-duplicate-named-capturing-groups-regex@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-dynamic-import@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-explicit-resource-management@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-exponentiation-operator@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-export-namespace-from@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-for-of@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-function-name@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-json-strings@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-literals@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-logical-assignment-operators@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-member-expression-literals@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-modules-amd@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-modules-commonjs@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-modules-systemjs@7.29.8 | https://github.com/babel/babel |
| @babel/plugin-transform-modules-umd@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-named-capturing-groups-regex@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-new-target@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-nullish-coalescing-operator@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-numeric-separator@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-object-rest-spread@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-object-super@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-optional-catch-binding@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-optional-chaining@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-parameters@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-private-methods@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-private-property-in-object@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-property-literals@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-regenerator@7.29.8 | https://github.com/babel/babel |
| @babel/plugin-transform-regexp-modifiers@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-reserved-words@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-shorthand-properties@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-spread@7.29.8 | https://github.com/babel/babel |
| @babel/plugin-transform-sticky-regex@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-template-literals@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-typeof-symbol@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-unicode-escapes@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-unicode-property-regex@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-unicode-regex@7.29.7 | https://github.com/babel/babel |
| @babel/plugin-transform-unicode-sets-regex@7.29.7 | https://github.com/babel/babel |
| @babel/preset-env@7.29.7 | https://github.com/babel/babel |
| @babel/preset-modules@0.1.6-no-external-plugins | https://github.com/babel/preset-modules |
| @babel/runtime@7.29.7 | https://github.com/babel/babel |
| @babel/template@7.29.7 | https://github.com/babel/babel |
| @babel/traverse@7.29.8 | https://github.com/babel/babel |
| @babel/types@7.29.8 | https://github.com/babel/babel |
| @bramus/specificity@2.4.2 | https://github.com/bramus/specificity |
| @canvas/image-data@1.1.0 | https://github.com/node-gfx/image-data |
| @csstools/css-calc@3.3.0 | https://github.com/csstools/postcss-plugins |
| @csstools/css-color-parser@4.2.2 | https://github.com/csstools/postcss-plugins |
| @csstools/css-parser-algorithms@4.0.0 | https://github.com/csstools/postcss-plugins |
| @csstools/css-tokenizer@4.0.0 | https://github.com/csstools/postcss-plugins |
| @exodus/bytes@1.15.1 | https://github.com/ExodusOSS/bytes |
| @jridgewell/gen-mapping@0.3.13 | https://github.com/jridgewell/sourcemaps |
| @jridgewell/remapping@2.3.5 | https://github.com/jridgewell/sourcemaps |
| @jridgewell/resolve-uri@3.1.2 | https://github.com/jridgewell/resolve-uri |
| @jridgewell/source-map@0.3.11 | https://github.com/jridgewell/sourcemaps |
| @jridgewell/sourcemap-codec@1.6.0 | https://github.com/jridgewell/sourcemaps |
| @jridgewell/trace-mapping@0.3.31 | https://github.com/jridgewell/sourcemaps |
| @napi-rs/lzma-linux-x64-gnu@1.5.1 | https://github.com/Brooooooklyn/lzma |
| @oxc-project/types@0.148.0 | https://github.com/oxc-project/oxc |
| @oxlint-tsgolint/linux-x64@7.0.2001 | https://github.com/oxc-project/tsgolint |
| @oxlint/binding-linux-x64-gnu@1.81.0 | https://github.com/oxc-project/oxc |
| @oxlint/binding-linux-x64-musl@1.81.0 | https://github.com/oxc-project/oxc |
| @quansync/fs@1.0.0 | https://github.com/quansync-dev/fs |
| @rolldown/binding-linux-x64-gnu@1.2.7 | https://github.com/rolldown/rolldown |
| @rolldown/binding-linux-x64-musl@1.2.7 | https://github.com/rolldown/rolldown |
| @rolldown/pluginutils@1.0.1 | https://github.com/rolldown/plugins |
| @rollup/plugin-babel@6.1.0 | https://github.com/rollup/plugins |
| @rollup/plugin-node-resolve@16.0.3 | https://github.com/rollup/plugins |
| @rollup/plugin-replace@6.0.3 | https://github.com/rollup/plugins |
| @rollup/plugin-terser@1.0.0 | https://github.com/rollup/plugins |
| @rollup/pluginutils@5.4.0 | https://github.com/rollup/plugins |
| @rollup/rollup-linux-x64-gnu@4.63.1 | https://github.com/rollup/rollup |
| @rollup/rollup-linux-x64-musl@4.63.1 | https://github.com/rollup/rollup |
| @types/chai@5.2.3 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @types/deep-eql@4.0.2 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @types/estree@1.0.9 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @types/node@24.13.3 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @types/react@19.2.18 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @types/react-dom@19.2.7 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @types/resolve@1.20.2 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @types/trusted-types@2.0.7 | https://github.com/DefinitelyTyped/DefinitelyTyped |
| @vite-pwa/assets-generator@1.0.2 | https://github.com/vite-pwa/assets-generator |
| @vitejs/plugin-react@6.1.1 | https://github.com/vitejs/vite-plugin-react |
| @vitest/mocker@5.0.0 | https://github.com/vitest-dev/vitest |
| @vitest/spy@5.0.0 | https://github.com/vitest-dev/vitest |
| acorn@8.18.0 | https://github.com/acornjs/acorn |
| ajv@8.20.0 | https://github.com/ajv-validator/ajv |
| array-buffer-byte-length@1.0.2 | https://github.com/inspect-js/array-buffer-byte-length |
| arraybuffer.prototype.slice@1.0.4 | https://github.com/es-shims/ArrayBuffer.prototype.slice |
| assertion-error@2.0.1 | https://github.com/chaijs/assertion-error |
| async@3.2.6 | https://github.com/caolan/async |
| async-function@1.0.0 | https://github.com/ljharb/async-function |
| available-typed-arrays@1.0.7 | https://github.com/inspect-js/available-typed-arrays |
| babel-plugin-polyfill-corejs2@0.4.17 | https://github.com/babel/babel-polyfills |
| babel-plugin-polyfill-corejs3@0.14.2 | https://github.com/babel/babel-polyfills |
| babel-plugin-polyfill-regenerator@0.6.8 | https://github.com/babel/babel-polyfills |
| balanced-match@1.0.2 | https://github.com/juliangruber/balanced-match |
| balanced-match@4.0.4 | https://github.com/juliangruber/balanced-match |
| bidi-js@1.1.0 | https://github.com/lojjic/bidi-js |
| brace-expansion@2.1.4 | https://github.com/juliangruber/brace-expansion |
| brace-expansion@5.0.9 | https://github.com/juliangruber/brace-expansion |
| browserslist@4.28.9 | https://github.com/browserslist/browserslist |
| buffer-from@1.1.2 | https://github.com/LinusU/buffer-from |
| cac@6.7.14 | https://github.com/egoist/cac |
| call-bind@1.0.9 | https://github.com/ljharb/call-bind |
| call-bind-apply-helpers@1.0.2 | https://github.com/ljharb/call-bind-apply-helpers |
| call-bound@1.0.4 | https://github.com/ljharb/call-bound |
| chai@6.2.2 | https://github.com/chaijs/chai |
| color@4.2.3 | https://github.com/Qix-/color |
| color-convert@2.0.1 | https://github.com/Qix-/color-convert |
| color-name@1.1.4 | https://github.com/colorjs/color-name |
| color-string@1.9.1 | https://github.com/Qix-/color-string |
| colorette@2.0.20 | https://github.com/jorgebucaran/colorette |
| commander@2.20.3 | https://github.com/tj/commander.js |
| common-tags@1.8.2 | https://github.com/zspecza/common-tags |
| consola@3.4.2 | https://github.com/unjs/consola |
| convert-source-map@2.0.0 | https://github.com/thlorenz/convert-source-map |
| core-js-compat@3.50.0 | https://github.com/zloirock/core-js |
| cross-spawn@7.0.6 | https://github.com/moxystudio/node-cross-spawn |
| crypto-random-string@2.0.0 | https://github.com/sindresorhus/crypto-random-string |
| css-tree@3.2.1 | https://github.com/csstree/csstree |
| csstype@3.2.3 | https://github.com/frenic/csstype |
| data-urls@7.0.0 | https://github.com/jsdom/data-urls |
| data-view-buffer@1.0.2 | https://github.com/inspect-js/data-view-buffer |
| data-view-byte-length@1.0.2 | https://github.com/inspect-js/data-view-byte-length |
| data-view-byte-offset@1.0.1 | https://github.com/inspect-js/data-view-byte-offset |
| debug@4.4.3 | https://github.com/debug-js/debug |
| decimal.js@10.6.0 | https://github.com/MikeMcl/decimal.js |
| decode-bmp@0.2.1 | https://github.com/LinusU/decode-bmp |
| decode-ico@0.4.1 | https://github.com/LinusU/decode-ico |
| deepmerge@4.3.1 | https://github.com/TehShrike/deepmerge |
| define-data-property@1.1.4 | https://github.com/ljharb/define-data-property |
| define-properties@1.2.1 | https://github.com/ljharb/define-properties |
| defu@6.1.7 | https://github.com/unjs/defu |
| dunder-proto@1.0.1 | https://github.com/es-shims/dunder-proto |
| es-abstract@1.24.2 | https://github.com/ljharb/es-abstract |
| es-abstract-get@1.0.0 | https://github.com/ljharb/es-abstract-get |
| es-define-property@1.0.1 | https://github.com/ljharb/es-define-property |
| es-errors@1.3.0 | https://github.com/ljharb/es-errors |
| es-module-lexer@2.3.2 | https://github.com/guybedford/es-module-lexer |
| es-object-atoms@1.1.2 | https://github.com/ljharb/es-object-atoms |
| es-set-tostringtag@2.1.0 | https://github.com/es-shims/es-set-tostringtag |
| es-to-primitive@1.3.4 | https://github.com/ljharb/es-to-primitive |
| escalade@3.2.0 | https://github.com/lukeed/escalade |
| estree-walker@2.0.2 | https://github.com/Rich-Harris/estree-walker |
| estree-walker@3.0.3 | https://github.com/Rich-Harris/estree-walker |
| eta@4.6.0 | https://github.com/bgub/eta |
| fast-deep-equal@3.1.3 | https://github.com/epoberezkin/fast-deep-equal |
| fast-json-stable-stringify@2.1.0 | https://github.com/epoberezkin/fast-json-stable-stringify |
| fdir@6.5.0 | https://github.com/thecodrr/fdir |
| for-each@0.3.5 | https://github.com/Raynos/for-each |
| fs-extra@9.1.0 | https://github.com/jprichardson/node-fs-extra |
| function-bind@1.1.2 | https://github.com/Raynos/function-bind |
| function.prototype.name@1.2.0 | https://github.com/es-shims/Function.prototype.name |
| functions-have-names@1.2.3 | https://github.com/inspect-js/functions-have-names |
| generator-function@2.0.1 | https://github.com/TimothyGu/generator-function |
| gensync@1.0.0-beta.2 | https://github.com/loganfsmyth/gensync |
| get-intrinsic@1.3.0 | https://github.com/ljharb/get-intrinsic |
| get-proto@1.0.1 | https://github.com/ljharb/get-proto |
| get-symbol-description@1.1.0 | https://github.com/inspect-js/get-symbol-description |
| globalthis@1.0.4 | https://github.com/ljharb/System.global |
| gopd@1.2.0 | https://github.com/ljharb/gopd |
| has-bigints@1.1.0 | https://github.com/ljharb/has-bigints |
| has-property-descriptors@1.0.2 | https://github.com/inspect-js/has-property-descriptors |
| has-proto@1.2.0 | https://github.com/inspect-js/has-proto |
| has-symbols@1.1.0 | https://github.com/inspect-js/has-symbols |
| has-tostringtag@1.0.2 | https://github.com/inspect-js/has-tostringtag |
| hasown@2.0.4 | https://github.com/inspect-js/hasOwn |
| html-encoding-sniffer@6.0.0 | https://github.com/jsdom/html-encoding-sniffer |
| internal-slot@1.1.0 | https://github.com/ljharb/internal-slot |
| is-array-buffer@3.0.5 | https://github.com/inspect-js/is-array-buffer |
| is-arrayish@0.3.4 | https://github.com/qix-/node-is-arrayish |
| is-async-function@2.1.1 | https://github.com/inspect-js/is-async-function |
| is-bigint@1.1.0 | https://github.com/inspect-js/is-bigint |
| is-boolean-object@1.2.2 | https://github.com/inspect-js/is-boolean-object |
| is-callable@1.2.7 | https://github.com/inspect-js/is-callable |
| is-core-module@2.16.2 | https://github.com/inspect-js/is-core-module |
| is-data-view@1.0.2 | https://github.com/inspect-js/is-data-view |
| is-date-object@1.1.0 | https://github.com/inspect-js/is-date-object |
| is-document.all@1.0.0 | https://github.com/inspect-js/is-document.all |
| is-finalizationregistry@1.1.1 | https://github.com/inspect-js/is-finalizationregistry |
| is-generator-function@1.1.2 | https://github.com/inspect-js/is-generator-function |
| is-map@2.0.3 | https://github.com/inspect-js/is-map |
| is-module@1.0.0 | https://github.com/component/is-module |
| is-negative-zero@2.0.3 | https://github.com/inspect-js/is-negative-zero |
| is-number-object@1.1.1 | https://github.com/inspect-js/is-number-object |
| is-obj@1.0.1 | https://github.com/sindresorhus/is-obj |
| is-potential-custom-element-name@1.0.1 | https://github.com/mathiasbynens/is-potential-custom-element-name |
| is-regex@1.2.1 | https://github.com/inspect-js/is-regex |
| is-regexp@1.0.0 | https://github.com/sindresorhus/is-regexp |
| is-set@2.0.3 | https://github.com/inspect-js/is-set |
| is-shared-array-buffer@1.0.4 | https://github.com/inspect-js/is-shared-array-buffer |
| is-stream@2.0.1 | https://github.com/sindresorhus/is-stream |
| is-string@1.1.1 | https://github.com/inspect-js/is-string |
| is-symbol@1.1.1 | https://github.com/inspect-js/is-symbol |
| is-typed-array@1.1.15 | https://github.com/inspect-js/is-typed-array |
| is-weakmap@2.0.2 | https://github.com/inspect-js/is-weakmap |
| is-weakref@1.1.1 | https://github.com/inspect-js/is-weakref |
| is-weakset@2.0.4 | https://github.com/inspect-js/is-weakset |
| isarray@2.0.5 | https://github.com/juliangruber/isarray |
| jiti@2.7.0 | https://github.com/unjs/jiti |
| js-tokens@4.0.0 | https://github.com/lydell/js-tokens |
| jsdom@29.1.1 | https://github.com/jsdom/jsdom |
| jsesc@3.1.0 | https://github.com/mathiasbynens/jsesc |
| json-schema-traverse@1.0.0 | https://github.com/epoberezkin/json-schema-traverse |
| json5@2.2.3 | https://github.com/json5/json5 |
| jsonfile@6.2.1 | https://github.com/jprichardson/node-jsonfile |
| jsonpointer@5.0.1 | https://github.com/janl/node-jsonpointer |
| leven@3.1.0 | https://github.com/sindresorhus/leven |
| lodash.debounce@4.0.8 | https://github.com/lodash/lodash |
| magic-string@0.30.21 | https://github.com/Rich-Harris/magic-string |
| magic-string@1.2.3 | https://github.com/Rich-Harris/magic-string |
| math-intrinsics@1.1.0 | https://github.com/es-shims/math-intrinsics |
| ms@2.1.3 | https://github.com/vercel/ms |
| nanoid@3.3.18 | https://github.com/ai/nanoid |
| node-releases@2.0.54 | https://github.com/chicoxyzzy/node-releases |
| object-inspect@1.13.4 | https://github.com/inspect-js/object-inspect |
| object-keys@1.1.1 | https://github.com/ljharb/object-keys |
| object.assign@4.1.7 | https://github.com/ljharb/object.assign |
| obug@2.1.4 | https://github.com/sxzz/obug |
| own-keys@1.0.2 | https://github.com/ljharb/own-keys |
| oxlint@1.81.0 | https://github.com/oxc-project/oxc |
| oxlint-tsgolint@7.0.2001 | https://github.com/oxc-project/tsgolint |
| parse5@8.0.1 | https://github.com/inikulin/parse5 |
| path-key@3.1.1 | https://github.com/sindresorhus/path-key |
| path-parse@1.0.7 | https://github.com/jbgutierrez/path-parse |
| picomatch@4.0.7 | https://github.com/micromatch/picomatch |
| possible-typed-array-names@1.1.0 | https://github.com/ljharb/possible-typed-array-names |
| postcss@8.5.27 | https://github.com/postcss/postcss |
| pretty-bytes@5.6.0 | https://github.com/sindresorhus/pretty-bytes |
| pretty-bytes@6.1.1 | https://github.com/sindresorhus/pretty-bytes |
| punycode@2.3.1 | https://github.com/mathiasbynens/punycode.js |
| quansync@1.0.0 | https://github.com/quansync-dev/quansync |
| reflect.getprototypeof@1.0.10 | https://github.com/es-shims/Reflect.getPrototypeOf |
| regenerate@1.4.2 | https://github.com/mathiasbynens/regenerate |
| regenerate-unicode-properties@10.2.2 | https://github.com/mathiasbynens/regenerate-unicode-properties |
| regexp.prototype.flags@1.5.4 | https://github.com/es-shims/RegExp.prototype.flags |
| regexpu-core@6.4.0 | https://github.com/mathiasbynens/regexpu-core |
| regjsgen@0.8.0 | https://github.com/bnjmnt4n/regjsgen |
| require-from-string@2.0.2 | https://github.com/floatdrop/require-from-string |
| resolve@1.22.12 | https://github.com/browserify/resolve |
| rolldown@1.2.7 | https://github.com/rolldown/rolldown |
| rollup@4.63.1 | https://github.com/rollup/rollup |
| safe-array-concat@1.1.4 | https://github.com/ljharb/safe-array-concat |
| safe-push-apply@1.0.0 | https://github.com/ljharb/safe-push-apply |
| safe-regex-test@1.1.0 | https://github.com/ljharb/safe-regex-test |
| set-function-length@1.2.2 | https://github.com/ljharb/set-function-length |
| set-function-name@2.0.2 | https://github.com/ljharb/set-function-name |
| set-proto@1.0.0 | https://github.com/ljharb/set-proto |
| sharp-ico@0.1.5 | https://github.com/ssnangua/sharp-ico |
| shebang-command@2.0.0 | https://github.com/kevva/shebang-command |
| shebang-regex@3.0.0 | https://github.com/sindresorhus/shebang-regex |
| side-channel@1.1.1 | https://github.com/ljharb/side-channel |
| side-channel-list@1.0.1 | https://github.com/ljharb/side-channel-list |
| side-channel-map@1.0.1 | https://github.com/ljharb/side-channel-map |
| side-channel-weakmap@1.0.2 | https://github.com/ljharb/side-channel-weakmap |
| simple-swizzle@0.2.4 | https://github.com/qix-/node-simple-swizzle |
| smob@1.6.2 | https://github.com/Tada5hi/smob |
| source-map-support@0.5.21 | https://github.com/evanw/node-source-map-support |
| stackback@0.0.2 | https://github.com/shtylman/node-stackback |
| std-env@4.2.0 | https://github.com/unjs/std-env |
| stop-iteration-iterator@1.1.0 | https://github.com/ljharb/stop-iteration-iterator |
| string.prototype.matchall@4.1.0 | https://github.com/es-shims/String.prototype.matchAll |
| string.prototype.trim@1.2.11 | https://github.com/es-shims/String.prototype.trim |
| string.prototype.trimend@1.0.10 | https://github.com/es-shims/String.prototype.trimEnd |
| string.prototype.trimstart@1.0.8 | https://github.com/es-shims/String.prototype.trimStart |
| strip-comments@2.0.1 | https://github.com/jonschlinkert/strip-comments |
| supports-preserve-symlinks-flag@1.0.0 | https://github.com/inspect-js/node-supports-preserve-symlinks-flag |
| symbol-tree@3.2.4 | https://github.com/jsdom/js-symbol-tree |
| temp-dir@2.0.0 | https://github.com/sindresorhus/temp-dir |
| tempy@0.6.0 | https://github.com/sindresorhus/tempy |
| tinybench@6.1.4 | https://github.com/tinylibs/tinybench |
| tinyexec@1.3.0 | https://github.com/tinylibs/tinyexec |
| tinyglobby@0.2.17 | https://github.com/SuperchupuDev/tinyglobby |
| tldts@7.4.12 | https://github.com/remusao/tldts |
| tldts-core@7.4.12 | https://github.com/remusao/tldts |
| to-data-view@1.1.0 | https://github.com/LinusU/to-data-view |
| tr46@6.0.0 | https://github.com/jsdom/tr46 |
| typed-array-buffer@1.0.3 | https://github.com/inspect-js/typed-array-buffer |
| typed-array-byte-length@1.0.3 | https://github.com/inspect-js/typed-array-byte-length |
| typed-array-byte-offset@1.0.4 | https://github.com/inspect-js/typed-array-byte-offset |
| typed-array-length@1.0.8 | https://github.com/inspect-js/typed-array-length |
| unbox-primitive@1.1.0 | https://github.com/ljharb/unbox-primitive |
| unconfig@7.5.0 | https://github.com/antfu-collective/unconfig |
| unconfig-core@7.5.0 | https://github.com/antfu-collective/unconfig |
| undici@7.29.1 | https://github.com/nodejs/undici |
| undici-types@7.18.2 | https://github.com/nodejs/undici |
| unicode-canonical-property-names-ecmascript@2.0.1 | https://github.com/mathiasbynens/unicode-canonical-property-names-ecmascript |
| unicode-match-property-ecmascript@2.0.0 | https://github.com/mathiasbynens/unicode-match-property-ecmascript |
| unicode-match-property-value-ecmascript@2.2.1 | https://github.com/mathiasbynens/unicode-match-property-value-ecmascript |
| unicode-property-aliases-ecmascript@2.2.0 | https://github.com/mathiasbynens/unicode-property-aliases-ecmascript |
| unique-string@2.0.0 | https://github.com/sindresorhus/unique-string |
| universalify@2.0.1 | https://github.com/RyanZim/universalify |
| upath@1.2.0 | https://github.com/anodynos/upath |
| update-browserslist-db@1.3.2 | https://github.com/browserslist/update-db |
| vite@8.2.2 | https://github.com/vitejs/vite |
| vite-plugin-pwa@1.3.0 | https://github.com/vite-pwa/vite-plugin-pwa |
| vitest@5.0.0 | https://github.com/vitest-dev/vitest |
| w3c-xmlserializer@5.0.0 | https://github.com/jsdom/w3c-xmlserializer |
| whatwg-mimetype@5.0.0 | https://github.com/jsdom/whatwg-mimetype |
| whatwg-url@16.0.1 | https://github.com/jsdom/whatwg-url |
| which-boxed-primitive@1.1.1 | https://github.com/inspect-js/which-boxed-primitive |
| which-builtin-type@1.2.1 | https://github.com/inspect-js/which-builtin-type |
| which-collection@1.0.2 | https://github.com/inspect-js/which-collection |
| which-typed-array@1.1.22 | https://github.com/inspect-js/which-typed-array |
| why-is-node-running@2.3.0 | https://github.com/mafintosh/why-is-node-running |
| workbox-background-sync@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-broadcast-update@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-build@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-cacheable-response@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-core@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-expiration@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-google-analytics@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-navigation-preload@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-precaching@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-range-requests@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-recipes@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-routing@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-strategies@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-streams@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-sw@7.4.1 | https://github.com/googlechrome/workbox |
| workbox-window@7.4.1 | https://github.com/googlechrome/workbox |
| xmlchars@2.2.0 | https://github.com/lddubeau/xmlchars |

</details>

### ISC(17件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| at-least-node@1.0.0 | https://github.com/RyanZim/at-least-node |
| electron-to-chromium@1.5.422 | https://github.com/Kilian/electron-to-chromium |
| foreground-child@3.3.1 | https://github.com/tapjs/foreground-child |
| get-own-enumerable-property-symbols@3.0.2 | https://github.com/mightyiam/get-own-enumerable-property-symbols |
| graceful-fs@4.2.11 | https://github.com/isaacs/node-graceful-fs |
| idb@7.1.1 | https://github.com/jakearchibald/idb |
| isexe@2.0.0 | https://github.com/isaacs/isexe |
| lru-cache@5.1.1 | https://github.com/isaacs/node-lru-cache |
| minimatch@5.1.9 | https://github.com/isaacs/minimatch |
| picocolors@1.1.1 | https://github.com/alexeyraspopov/picocolors |
| saxes@6.0.0 | https://github.com/lddubeau/saxes |
| semver@6.3.1 | https://github.com/npm/node-semver |
| semver@7.8.5 | https://github.com/npm/node-semver |
| siginfo@2.0.0 | https://github.com/emilbayes/siginfo |
| signal-exit@4.1.0 | https://github.com/tapjs/signal-exit |
| which@2.0.2 | https://github.com/isaacs/node-which |
| yallist@3.1.1 | https://github.com/isaacs/yallist |

</details>

### Apache-2.0(15件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| @img/sharp-linux-x64@0.33.5 | https://github.com/lovell/sharp |
| @img/sharp-linuxmusl-x64@0.33.5 | https://github.com/lovell/sharp |
| @playwright/test@1.62.1 | https://github.com/microsoft/playwright |
| @trickfilm400/rollup-plugin-off-main-thread@3.0.0-pre1 | https://github.com/Trickfilm400/rollup-plugin-off-main-thread |
| baseline-browser-mapping@2.11.21 | https://github.com/web-platform-dx/baseline-browser-mapping |
| detect-libc@2.1.2 | https://github.com/lovell/detect-libc |
| ejs@3.1.10 | https://github.com/mde/ejs |
| expect-type@1.4.0 | https://github.com/mmkal/expect-type |
| filelist@1.0.6 | https://github.com/mde/filelist |
| jake@10.9.4 | https://github.com/jakejs/jake |
| playwright@1.62.1 | https://github.com/microsoft/playwright |
| playwright-core@1.62.1 | https://github.com/microsoft/playwright |
| sharp@0.33.5 | https://github.com/lovell/sharp |
| typescript@6.0.3 | https://github.com/microsoft/TypeScript |
| xml-name-validator@5.0.0 | https://github.com/jsdom/xml-name-validator |

</details>

### BlueOak-1.0.0(8件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| @isaacs/cliui@9.0.0 | https://github.com/isaacs/cliui |
| glob@11.1.0 | https://github.com/isaacs/node-glob |
| jackspeak@4.2.3 | https://github.com/isaacs/jackspeak |
| lru-cache@11.5.2 | https://github.com/isaacs/node-lru-cache |
| minimatch@10.2.6 | https://github.com/isaacs/minimatch |
| minipass@7.1.3 | https://github.com/isaacs/minipass |
| package-json-from-dist@1.0.1 | https://github.com/isaacs/package-json-from-dist |
| path-scurry@2.0.2 | https://github.com/isaacs/path-scurry |

</details>

### BSD-2-Clause(6件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| entities@8.1.0 | https://github.com/fb55/entities |
| esutils@2.0.3 | https://github.com/estools/esutils |
| regjsparser@0.13.2 | https://github.com/jviereck/regjsparser |
| stringify-object@3.3.0 | https://github.com/yeoman/stringify-object |
| terser@5.51.2 | https://github.com/terser/terser |
| webidl-conversions@8.0.1 | https://github.com/jsdom/webidl-conversions |

</details>

### BSD-3-Clause(6件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| fast-uri@3.1.7 | https://github.com/fastify/fast-uri |
| serialize-javascript@7.1.1 | https://github.com/yahoo/serialize-javascript |
| source-map@0.6.1 | https://github.com/mozilla/source-map |
| source-map@0.8.0 | https://github.com/mozilla/source-map |
| source-map-js@1.2.1 | https://github.com/7rulnik/source-map-js |
| tough-cookie@6.0.2 | https://github.com/salesforce/tough-cookie |

</details>

### MPL-2.0(4件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| ico-endec@0.1.6 | https://github.com/kettek/ico-endec-js |
| lightningcss@1.33.0 | https://github.com/parcel-bundler/lightningcss |
| lightningcss-linux-x64-gnu@1.33.0 | https://github.com/parcel-bundler/lightningcss |
| lightningcss-linux-x64-musl@1.33.0 | https://github.com/parcel-bundler/lightningcss |

</details>

### LGPL-3.0-or-later(2件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| @img/sharp-libvips-linux-x64@1.0.4 | https://github.com/lovell/sharp-libvips |
| @img/sharp-libvips-linuxmusl-x64@1.0.4 | https://github.com/lovell/sharp-libvips |

</details>

### MIT-0(2件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| @csstools/color-helpers@6.1.1 | https://github.com/csstools/postcss-plugins |
| @csstools/css-syntax-patches-for-csstree@1.1.12 | https://github.com/csstools/postcss-plugins |

</details>

### (MIT OR CC0-1.0)(1件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| type-fest@0.16.0 | https://github.com/sindresorhus/type-fest |

</details>

### CC-BY-4.0(1件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| caniuse-lite@1.0.30001810 | https://github.com/browserslist/caniuse-lite |

</details>

### CC0-1.0(1件)

<details><summary>一覧を表示</summary>

| package | repository |
|---|---|
| mdn-data@2.27.1 | https://github.com/mdn/data |

</details>


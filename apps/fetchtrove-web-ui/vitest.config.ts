import { defineConfig } from 'vitest/config'

export default defineConfig({
  test: {
    // jsdomの準備はテストファイルごとに掛かり、実行時間の9割を占めていたため、
    // 既定はnodeにする。DOMやlocationが要るテストは、ファイルの先頭に
    // `// @vitest-environment jsdom`を書く。
    environment: 'node',
    include: ['src/**/*.test.ts'],
  },
})

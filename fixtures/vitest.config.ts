import { defineConfig } from 'vitest/config';

// Differential test fixtures: runs LosslessCut's own TypeScript modules and records
// their outputs as JSON, which the Rust port compares against in its tests.
export default defineConfig({
  test: {
    include: ['gen-*.ts'],
    environment: 'node',
    setupFiles: ['./setup.ts'],
    fileParallelism: false,
  },
});

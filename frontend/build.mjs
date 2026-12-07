// Bundles the React dashboard into the Python package's static directory.
// esbuild 0.14 is used deliberately: it still runs on the Node 12 toolchain
// available on profiling hosts, and the output is a single classic script.
import * as esbuild from "esbuild";
import { copyFileSync, mkdirSync } from "fs";
import { dirname, join } from "path";
import { fileURLToPath } from "url";

const root = dirname(fileURLToPath(import.meta.url));
const staticDir = join(root, "..", "src", "hg_profiler", "web", "static");
mkdirSync(staticDir, { recursive: true });
mkdirSync(join(staticDir, "fonts"), { recursive: true });
copyFileSync(join(root, "src", "styles.css"), join(staticDir, "styles.css"));

const fontFiles = [
  ["ibm-plex-sans", "ibm-plex-sans-latin-400-normal.woff2", "plex-sans-400.woff2"],
  ["ibm-plex-sans", "ibm-plex-sans-latin-500-normal.woff2", "plex-sans-500.woff2"],
  ["ibm-plex-sans", "ibm-plex-sans-latin-600-normal.woff2", "plex-sans-600.woff2"],
  ["ibm-plex-mono", "ibm-plex-mono-latin-400-normal.woff2", "plex-mono-400.woff2"],
  ["ibm-plex-mono", "ibm-plex-mono-latin-500-normal.woff2", "plex-mono-500.woff2"],
];
for (const [pkg, source, target] of fontFiles) {
  copyFileSync(
    join(root, "node_modules", "@fontsource", pkg, "files", source),
    join(staticDir, "fonts", target)
  );
}

const options = {
  entryPoints: [join(root, "src", "main.jsx")],
  outfile: join(staticDir, "app.js"),
  bundle: true,
  minify: true,
  sourcemap: false,
  target: ["es2018"],
  loader: { ".js": "jsx", ".jsx": "jsx" },
  jsxFactory: "React.createElement",
  jsxFragment: "React.Fragment",
  define: { "process.env.NODE_ENV": '"production"' },
  logLevel: "info",
};

async function run() {
  if (process.argv.includes("--watch")) {
    await esbuild.build({
      ...options,
      watch: {
        onRebuild(error) {
          if (error) console.error("rebuild failed:", error);
          else console.log("rebuilt", new Date().toLocaleTimeString());
        },
      },
    });
    console.log("watching frontend sources...");
  } else {
    await esbuild.build(options);
  }
}

run().catch((error) => {
  console.error(error);
  process.exit(1);
});

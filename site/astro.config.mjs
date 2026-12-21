// @ts-check
import { execFileSync } from "node:child_process";
import { defineConfig } from "astro/config";
import sitemap from "@astrojs/sitemap";

// A page's <lastmod> in the sitemap is the last commit that touched what it is made from, and never the time of
// the build: a sitemap in which every page changed on every deploy gives a crawler no reason to believe any of
// them. What every page is made from counts for each, since the head and the styles are in every page's HTML.
const SHARED = ["src/layouts", "src/components", "src/consts.ts", "src/styles.css", "src/scripts"];
const made = (/** @type {string} */ pathname) => {
  const page = pathname === "/" ? "index" : pathname.replace(/^\/|\/$/g, "");
  return [`src/pages/${page}.astro`, `src/pages/${page}/index.astro`, ...SHARED];
};

// A shallow clone knows one commit, so every page would date to it: the build's time under another name. The
// deploy asks for the whole history; where there is none, no date is better than a wrong one.
const shallow = (() => {
  try {
    return execFileSync("git", ["rev-parse", "--is-shallow-repository"], { cwd: import.meta.dirname, encoding: "utf8" }).trim() === "true";
  } catch {
    return true;
  }
})();
if (shallow) console.warn("[sitemap] shallow or missing git history: no <lastmod> is written");

const lastmod = (/** @type {string} */ pathname) => {
  if (shallow) return undefined;
  try {
    const iso = execFileSync("git", ["log", "-1", "--format=%cI", "--", ...made(pathname)], { cwd: import.meta.dirname, encoding: "utf8" }).trim();
    return iso ? new Date(iso) : undefined;
  } catch {
    return undefined;
  }
};

export default defineConfig({
  site: "https://limtui.furkankly.dev",
  // Every address ends in a slash, here, in each page's canonical link and on the host (public/vercel.json), so a
  // page has one address and not two a search engine has to choose between.
  trailingSlash: "always",
  integrations: [
    sitemap({
      filter: (page) => !page.endsWith("/404/"),
      serialize(item) {
        const mod = lastmod(new URL(item.url).pathname);
        if (mod) item.lastmod = mod.toISOString();
        return item;
      },
    }),
  ],
  server: { host: "127.0.0.1", port: 4338 },
  devToolbar: { enabled: false },
});

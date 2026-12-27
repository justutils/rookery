import { defineConfig } from "vite";

export default defineConfig({
  build: {
    // The console is a page of its own, so the others never load its libraries.
    rolldownOptions: { input: ["index.html", "console.html"] },
  },
});

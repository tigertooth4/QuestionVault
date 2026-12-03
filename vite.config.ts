import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

// https://vite.dev/config/
export default defineConfig(async () => ({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    // v0.45.0 iPad 版：tauri ios dev 从设备/模拟器访问开发服务器
    host: true,
  },
  envPrefix: ["VITE_", "TAURI_"],
}));

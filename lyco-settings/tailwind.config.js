/** @type {import('tailwindcss').Config} */
export default {
  content: ["./index.html", "./src/**/*.{js,ts,jsx,tsx}"],
  theme: {
    extend: {
      fontFamily: {
        sans: ['"Segoe UI Variable"', '"Segoe UI"', "system-ui", "sans-serif"],
      },
      colors: {
        canvas: "#111113",
        sidebar: "#0D0D0F",
        card: "#18181B",
      },
    },
  },
  plugins: [],
};

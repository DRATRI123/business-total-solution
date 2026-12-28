import js from "@eslint/js";
import a11y from "eslint-plugin-jsx-a11y";
import hooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default tseslint.config(
  {
    ignores: [
      "**/dist/**",
      "**/node_modules/**",
      "**/target/**",
      "packages/api-client/src/schema.ts",
      "backend/**",
      ".claude/**",
      "docs/**",
      "infrastructure/**",
    ],
  },
  js.configs.recommended,
  {
    files: ["**/*.{ts,tsx}"],
    extends: [tseslint.configs.recommendedTypeChecked],
    languageOptions: {
      parserOptions: { projectService: { allowDefaultProject: ["*.ts"] }, tsconfigRootDir: import.meta.dirname },
    },
    rules: {
      "@typescript-eslint/no-unused-vars": ["error", { argsIgnorePattern: "^_", ignoreRestSiblings: true }],
      "@typescript-eslint/no-misused-promises": ["error", { checksVoidReturn: { attributes: false } }],
      // Money is a decimal string: these turn it into a float.
      "no-restricted-syntax": [
        "error",
        { selector: "CallExpression[callee.name=/^(parseFloat)$/]", message: "Use dec() from @businessos/format." },
      ],
    },
  },
  {
    files: ["**/*.tsx"],
    extends: [a11y.flatConfigs.strict, hooks.configs.flat["recommended-latest"]],
    languageOptions: { globals: globals.browser },
    rules: {
      // Focus moves only where a dialog, a till or a sign-in form just opened.
      "jsx-a11y/no-autofocus": "off",
    },
  },
  {
    // React Hook Form hands out callback refs and submit handlers, which this rule takes for ref reads.
    files: ["apps/admin-web/src/lib/forms.tsx"],
    rules: { "react-hooks/refs": "off" },
  },
  { files: ["**/*.{js,mjs}"], languageOptions: { globals: { ...globals.node, ...globals.browser } } },
);

import { config } from "zod";

// Our content security policy forbids generated code. Must run before any schema is created: first import in main.tsx.
config({ jitless: true });

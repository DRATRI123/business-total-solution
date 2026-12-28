# Dependency map

```mermaid
flowchart TD
  S[Schema + domain + contracts + kernel] --> A3[Masters, stock, purchasing APIs]
  S --> A5[Orders, invoices, payments, sync APIs]
  S --> A4[Admin web]
  S --> A6[Offline engine]
  S --> A8[Marketing service]
  A3 & A5 & A4 & A8 --> I1{{Integration 1}}
  A6 --> A7[Tauri MR + POS app]
  I1 --> A7
  I1 --> Q[Independent QA + security]
  A7 --> Q
  Q --> N[Portals, ecommerce, external integrations]
```

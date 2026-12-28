"""What customers really bought: issued invoices less credit notes. Shared by segments and insights.

Row level security limits every table here to the current organization.
"""

from psycopg import sql

# Quantity kept per invoice line, purchase dates in the organization's calendar.
NET_LINES = sql.SQL("""
net_lines AS (
  SELECT ii.invoice_id, ii.variant_id, ii.quantity - coalesce(r.quantity, 0) AS quantity
  FROM invoice_items ii
  LEFT JOIN (SELECT invoice_item_id, sum(quantity) AS quantity FROM credit_note_items GROUP BY 1) r
    ON r.invoice_item_id = ii.id
)""")

# A fully returned invoice is not a purchase, but its money still nets to zero in total_spent.
NET_INVOICES = sql.SQL("""
net_invoices AS (
  SELECT i.id, i.customer_id, i.invoice_date, i.grand_total - coalesce(c.total, 0) AS net_total,
         k.invoice_id IS NOT NULL AS kept
  FROM invoices i
  LEFT JOIN (SELECT invoice_id, sum(grand_total) AS total FROM credit_notes GROUP BY 1) c ON c.invoice_id = i.id
  LEFT JOIN (SELECT DISTINCT invoice_id FROM net_lines WHERE quantity > 0) k ON k.invoice_id = i.id
)""")

METRICS = sql.SQL("""
metrics AS (
  SELECT customer_id, count(*) FILTER (WHERE kept) AS order_count,
         max(invoice_date) FILTER (WHERE kept) AS last_purchase, sum(net_total) AS total_spent
  FROM net_invoices GROUP BY customer_id
)""")

TODAY = sql.SQL("""
today AS (
  SELECT (now() AT TIME ZONE timezone)::date AS today, timezone FROM organizations WHERE id = app_current_org()
)""")

# Approved customers without the walk-in customer, who stands for anonymous counter sales.
CUSTOMERS = sql.SQL("p.kind = 'customer' AND p.status = 'approved' AND p.code <> 'WALKIN'")

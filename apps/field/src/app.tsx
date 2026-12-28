import { EmptyState, PageSkeleton, Toaster } from "@businessos/ui";
import { useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { HashRouter, Navigate, Route, Routes } from "react-router";
import { APP, SessionContext, followSync, useCan } from "./lib/data";
import { explain } from "./lib/labels";
import { native } from "./lib/native";
import { useTheme } from "./lib/theme";
import { CustomerFormPage, OrderPage, PaymentPage, VisitPage } from "./screens/forms";
import { CustomerPage, CustomersPage } from "./screens/customers";
import { EditRecordPage, RecordPage, RecordsPage, RefusedPage } from "./screens/records";
import { SalePage } from "./screens/sale";
import { SignIn, StartProblem } from "./screens/sign-in";
import { Shell } from "./shell";

export function App() {
  const theme = useTheme();
  const app = useQuery({ queryKey: APP, queryFn: native.start, staleTime: Infinity });
  useEffect(() => {
    const listening = followSync();
    const wake = () => {
      // Signed out: there is nothing to sync.
      if (document.visibilityState === "visible") native.syncNow().catch(() => {});
    };
    window.addEventListener("online", wake);
    document.addEventListener("visibilitychange", wake);
    return () => {
      void listening.then((stop) => stop());
      window.removeEventListener("online", wake);
      document.removeEventListener("visibilitychange", wake);
    };
  }, []);
  const { data, error } = app;
  return (
    <>
      {data?.session ? (
        <SessionContext value={{ ...data.session, platform: data.platform, server: data.server ?? "" }}>
          <HashRouter key={data.session.me.user.id}>
            <Pages />
          </HashRouter>
        </SessionContext>
      ) : data ? (
        <SignIn server={data.server} />
      ) : error ? (
        <StartProblem message={explain(error)} onRetry={() => void app.refetch()} />
      ) : (
        <main className="p-6">
          <PageSkeleton />
        </main>
      )}
      <Toaster theme={theme} />
    </>
  );
}

function Pages() {
  const can = useCan();
  const customers = can("customers.read");
  return (
    <Routes>
      <Route element={<Shell />}>
        <Route
          index
          element={<Navigate to={can("pos.sell") ? "/sale" : customers ? "/customers" : "/records"} replace />}
        />
        {can("pos.sell") && <Route path="sale" element={<SalePage />} />}
        {customers && <Route path="customers" element={<CustomersPage />} />}
        {customers && <Route path="customers/:id" element={<CustomerPage />} />}
        {can("customers.write") && <Route path="new/customer" element={<CustomerFormPage />} />}
        {can("orders.create") && <Route path="new/order" element={<OrderPage />} />}
        {can("visits.create") && <Route path="new/visit" element={<VisitPage />} />}
        {can("payments.create") && <Route path="new/payment" element={<PaymentPage />} />}
        <Route path="records" element={<RecordsPage />} />
        <Route path="records/:id" element={<RecordPage />} />
        <Route path="records/:id/edit" element={<EditRecordPage />} />
        <Route path="refused" element={<RefusedPage />} />
        <Route path="*" element={<EmptyState title="This page is not available for your role" />} />
      </Route>
    </Routes>
  );
}

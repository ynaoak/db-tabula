import { Navigate, Route, Routes } from "react-router-dom";
import { OfflineBanner } from "./components/OfflineBanner";
import { Toaster } from "./components/Toaster";
import DocsPage from "./pages/DocsPage";
import EditorPage from "./pages/EditorPage";
import LandingPage from "./pages/LandingPage";

export default function App() {
  return (
    <>
      <OfflineBanner />
      <Toaster />
      <Routes>
        <Route path="/" element={<LandingPage />} />
        <Route path="/docs" element={<DocsPage />} />
        <Route path="/app" element={<EditorPage />} />
        <Route path="*" element={<Navigate to="/" replace />} />
      </Routes>
    </>
  );
}

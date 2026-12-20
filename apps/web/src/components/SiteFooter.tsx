import { Link } from "react-router-dom";
import { useT } from "../i18n";
import { Logo } from "./Logo";
import { GITHUB_URL } from "./SiteHeader";

/** Footer shared by the landing and documentation pages. */
export function SiteFooter() {
  const t = useT();
  return (
    <footer className="border-t border-gray-800/80 bg-gray-950">
      <div className="mx-auto flex max-w-6xl flex-col gap-4 px-6 py-8 text-sm text-gray-500 sm:flex-row sm:items-center sm:justify-between">
        <div className="flex items-center gap-2">
          <Logo size={18} className="text-gray-600" />
          <span>{t.site.footer.license}</span>
        </div>
        <nav className="flex items-center gap-5">
          <Link to="/docs" className="hover:text-gray-300">
            {t.site.footer.docs}
          </Link>
          <Link to="/app" className="hover:text-gray-300">
            {t.site.footer.editor}
          </Link>
          <a href={GITHUB_URL} target="_blank" rel="noreferrer" className="hover:text-gray-300">
            {t.site.footer.github}
          </a>
        </nav>
      </div>
    </footer>
  );
}

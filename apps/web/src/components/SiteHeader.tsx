import { Link, NavLink } from "react-router-dom";
import { useT } from "../i18n";
import { LangToggle } from "./LangToggle";
import { Logo } from "./Logo";
import { MobileMenu } from "./MobileMenu";

const GITHUB_URL = "https://github.com/ynaoak/db-tabula";

/** Top navigation shared by the landing and documentation pages. */
export function SiteHeader() {
  const t = useT();
  const nav = [
    { to: "/", label: t.site.nav.home, end: true },
    { to: "/docs", label: t.site.nav.docs, end: false },
  ];

  const linkClass = ({ isActive }: { isActive: boolean }) =>
    // `text-sm` belongs here rather than on the desktop <nav>: the panel has
    // no such wrapper, and inheriting 16px made its links a size larger than
    // the GitHub link beside them.
    `rounded-md px-3 py-1.5 text-sm transition-colors ${
      isActive ? "text-gray-100" : "text-gray-400 hover:text-gray-100"
    }`;

  return (
    <header className="sticky top-0 z-30 border-b border-gray-800/80 bg-gray-950/80 backdrop-blur supports-[backdrop-filter]:bg-gray-950/60">
      <div className="mx-auto flex h-14 max-w-6xl items-center justify-between gap-3 px-4 sm:px-6">
        <Link to="/" className="group flex min-w-0 items-center gap-2">
          <Logo
            size={22}
            className="shrink-0 text-brand-500 transition-transform group-hover:scale-105"
          />
          <span className="truncate font-semibold tracking-tight text-gray-100">
            db<span className="text-brand-500">·</span>tabula
          </span>
        </Link>

        {/* Wide: the full row. The links carry no test ids, so the two layouts
            can both live in the DOM and be switched with CSS. */}
        <nav className="hidden items-center gap-1 md:flex">
          {nav.map((item) => (
            <NavLink key={item.to} to={item.to} end={item.end} className={linkClass}>
              {item.label}
            </NavLink>
          ))}
          <a
            href={GITHUB_URL}
            target="_blank"
            rel="noreferrer"
            className="rounded-md px-3 py-1.5 text-gray-400 transition-colors hover:text-gray-100"
          >
            {t.site.nav.github}
          </a>
          <Link
            to="/app"
            className="ml-2 rounded-md bg-brand-700 px-3.5 py-1.5 font-medium text-white transition-colors hover:bg-brand-600"
          >
            {t.site.nav.openEditor}
          </Link>
          <span className="ml-2">
            <LangToggle variant="site" />
          </span>
        </nav>

        {/* Narrow: the same destinations, stacked behind a hamburger. Five
            controls in a row need ~525px and the phone gives 390. */}
        <div className="flex items-center gap-2 md:hidden">
          <Link
            to="/app"
            className="whitespace-nowrap rounded-md bg-brand-700 px-3 py-1.5 text-sm font-medium text-white transition-colors hover:bg-brand-600"
          >
            {t.site.nav.openEditor}
          </Link>
          <MobileMenu label={t.site.nav.menu} testId="site-menu" role="menu">
            {(close) => (
              <>
                {nav.map((item) => (
                  <NavLink
                    key={item.to}
                    to={item.to}
                    end={item.end}
                    onClick={close}
                    className={linkClass}
                    role="menuitem"
                  >
                    {item.label}
                  </NavLink>
                ))}
                <a
                  href={GITHUB_URL}
                  target="_blank"
                  rel="noreferrer"
                  onClick={close}
                  role="menuitem"
                  className="rounded-md px-3 py-1.5 text-sm text-gray-400 transition-colors hover:text-gray-100"
                >
                  {t.site.nav.github}
                </a>
                <div className="mt-1 border-t border-gray-800 px-3 pt-2">
                  <LangToggle variant="site" />
                </div>
              </>
            )}
          </MobileMenu>
        </div>
      </div>
    </header>
  );
}

export { GITHUB_URL };

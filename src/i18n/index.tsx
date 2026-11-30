import React, { createContext, useContext, useEffect } from "react";
import { RTL_LOCALES, translations, type Locale, type TranslationDict } from "./locales";

interface I18nContextValue {
  locale: Locale;
  isRtl: boolean;
  t: TranslationDict;
  setLocale: (locale: Locale) => void;
}

const I18nContext = createContext<I18nContextValue>({
  locale: "en",
  isRtl: false,
  t: translations.en,
  setLocale: () => {},
});

export function I18nProvider({
  locale,
  onChangeLocale,
  children,
}: {
  locale: Locale;
  onChangeLocale: (l: Locale) => void;
  children: React.ReactNode;
}) {
  const isRtl = RTL_LOCALES.has(locale);
  const t = (translations[locale] ?? translations.en) as TranslationDict;

  useEffect(() => {
    document.documentElement.lang = locale;
    document.documentElement.dir = isRtl ? "rtl" : "ltr";
  }, [locale, isRtl]);

  return (
    <I18nContext.Provider value={{ locale, isRtl, t, setLocale: onChangeLocale }}>
      {children}
    </I18nContext.Provider>
  );
}

export function useI18n() {
  return useContext(I18nContext);
}

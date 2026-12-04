import i18n from 'i18next';
import { initReactI18next } from 'react-i18next';
import { en } from './en';
import type { Resources } from './en';
import { ru } from './ru';
import { initialLang } from '@/store/appStore';

declare module 'i18next' {
  interface CustomTypeOptions {
    defaultNS: 'translation';
    resources: { translation: Resources };
  }
}

void i18n.use(initReactI18next).init({
  resources: { en: { translation: en }, ru: { translation: ru } },
  lng: initialLang(),
  fallbackLng: 'en',
  interpolation: { escapeValue: false },
  returnNull: false,
});

export default i18n;

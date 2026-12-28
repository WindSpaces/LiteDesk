/// <reference types="vite/client" />

interface ImportMetaEnv {
  readonly VITE_DEFAULT_SERVER_URL?: string;
  readonly VITE_DEFAULT_DEVICE_ID?: string;
  readonly VITE_DEFAULT_SERVER_TOKEN?: string;
  readonly VITE_DEFAULT_CERT_FINGERPRINT?: string;
  readonly VITE_DEFAULT_INSECURE_TLS?: string;
  readonly VITE_DEFAULT_UPDATE_URL?: string;
}

interface ImportMeta {
  readonly env: ImportMetaEnv;
}

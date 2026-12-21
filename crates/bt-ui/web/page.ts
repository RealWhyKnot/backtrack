export type PageHandle = {
  cleanup?: () => void;
  canLeave?: () => Promise<boolean>;
};

export type Page = {
  mount: (container: HTMLElement, params: URLSearchParams) => Promise<PageHandle>;
};

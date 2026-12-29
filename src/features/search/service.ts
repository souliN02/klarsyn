import type * as api from "../../lib/api";
import type { Problem } from "../../lib/rust/Problem";
import type { Status } from "../../lib/rust/Status";
import { Store } from "../../lib/store";

type Api = Pick<typeof api, "status">;

type ServiceView = {
  status: Status | null;
  /** Why the service doesn't answer. */
  problem: Problem | null;
};

/** The search service, and how complete its index is. */
export class Service extends Store<ServiceView> {
  readonly #api: Api;

  constructor(api: Api) {
    super({ status: null, problem: null });
    this.#api = api;
  }

  check = async () => {
    try {
      this.show({ status: await this.#api.status(), problem: null });
    } catch (problem) {
      this.show({ status: null, problem: problem as Problem });
    }
  };
}

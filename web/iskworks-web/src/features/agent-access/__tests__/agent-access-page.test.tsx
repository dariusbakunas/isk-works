import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router";
import { beforeEach, describe, expect, test, vi } from "vitest";

import type { AccessToken } from "../../../api/access-tokens";
import { ApiError } from "../../../api/workspace";
import { AgentAccessPage } from "../agent-access-page";

const api = vi.hoisted(() => ({
  listAccessTokens: vi.fn(),
  createAccessToken: vi.fn(),
  revokeAccessToken: vi.fn(),
}));

vi.mock("../../../api/access-tokens", () => api);

const TOKEN = "iskw_SYNTHETICSYNTHETICSYNTHETICSYNTHETICSYNa1b2";

function token(overrides: Partial<AccessToken> = {}): AccessToken {
  return {
    id: "token-1",
    name: "Laptop agent",
    tokenHint: "a1b2",
    createdAt: "2026-12-01T10:00:00Z",
    expiresAt: new Date(Date.now() + 86_400_000).toISOString(),
    lastUsedAt: null,
    ...overrides,
  };
}

function listed(tokens: AccessToken[], mcpEnabled = true) {
  api.listAccessTokens.mockResolvedValue({ mcpEnabled, tokens });
}

function renderPage() {
  return render(
    <MemoryRouter>
      <AgentAccessPage />
    </MemoryRouter>,
  );
}

/** Every attribute value in the document, where replay masking doesn't reach. */
function attributeText(): string {
  return [...document.querySelectorAll("*")]
    .flatMap((element) => [...element.attributes].map((attribute) => attribute.value))
    .join("\n");
}

async function createToken(user: ReturnType<typeof userEvent.setup>, name = "Laptop agent") {
  await user.type(await screen.findByLabelText("Name"), name);
  await user.click(screen.getByRole("button", { name: "Create token" }));
}

beforeEach(() => {
  vi.resetAllMocks();
  listed([]);
  api.createAccessToken.mockResolvedValue({ ...token(), token: TOKEN });
  api.revokeAccessToken.mockResolvedValue(undefined);
});

describe("Agent access page", () => {
  test("says what an agent sends on, and starts empty with the form", async () => {
    renderPage();

    expect(
      screen.getByText(
        "Your agent sends what it reads to its AI provider. That includes wallet balances, character names, whom you trade with, your trades and wallet history, stock, orders and your notes on tickets.",
      ),
    ).toBeInTheDocument();
    expect(await screen.findByText("No tokens yet.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Create token" })).toBeInTheDocument();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
  });

  test("creates with the trimmed name and 90 days unless another expiry is chosen", async () => {
    const user = userEvent.setup();
    renderPage();

    await createToken(user, "  Laptop agent ");
    expect(api.createAccessToken).toHaveBeenLastCalledWith({ name: "Laptop agent", expiresInDays: 90 });

    await user.type(screen.getByLabelText("Name"), "Second");
    await user.selectOptions(screen.getByLabelText("Expires after"), "365 days");
    await user.click(screen.getByRole("button", { name: "Create token" }));
    expect(api.createAccessToken).toHaveBeenLastCalledWith({ name: "Second", expiresInDays: 365 });
  });

  test("shows the token and setup command once, hidden from replay and in no attribute", async () => {
    const user = userEvent.setup();
    const { unmount } = renderPage();
    await createToken(user);

    const shown = await screen.findByText(TOKEN);
    const command = screen.getByText(/^claude mcp add .*\/api\/mcp --header/);
    expect(command).toHaveTextContent(`Bearer ${TOKEN}`);
    expect(shown.closest("[data-private]")).toHaveAttribute("data-private", "delete");
    expect(command.closest("[data-private]")).toHaveAttribute("data-private", "delete");
    expect(attributeText()).not.toContain("SYNTHETIC");
    expect(screen.getByText(/You won't see this again/)).toBeInTheDocument();
    expect(api.listAccessTokens).toHaveBeenCalledTimes(2);

    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(document.body.textContent).not.toContain("SYNTHETIC");

    await createToken(user);
    await screen.findByText(TOKEN);
    unmount();
    renderPage();
    await screen.findByText("No tokens yet.");
    expect(document.body.textContent).not.toContain("SYNTHETIC");
  });

  test("copies the token and the command, and says when copying fails", async () => {
    const user = userEvent.setup();
    renderPage();
    await createToken(user);

    await user.click(await screen.findByRole("button", { name: "Copy token" }));
    expect(await navigator.clipboard.readText()).toBe(TOKEN);
    await user.click(screen.getByRole("button", { name: "Copy command" }));
    expect(await navigator.clipboard.readText()).toMatch(/^claude mcp add /);

    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValueOnce(new Error("denied"));
    await user.click(screen.getAllByRole("button", { name: "Copied" })[0]);
    expect(await screen.findByText("Couldn't copy. Select the text and copy it yourself.")).toBeInTheDocument();
  });

  test("puts a name error by the field, and other errors in an alert", async () => {
    const user = userEvent.setup();
    renderPage();
    api.createAccessToken.mockRejectedValueOnce(
      new ApiError(400, {
        code: "validation_failed",
        message: "Check the fields.",
        fields: { name: "Name must be 1 to 60 characters." },
      }),
    );
    await user.click(await screen.findByRole("button", { name: "Create token" }));
    expect(await screen.findByText("Name must be 1 to 60 characters.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    api.createAccessToken.mockRejectedValueOnce(
      new ApiError(409, { code: "conflict", message: "You already have 10 active tokens. Revoke one first." }),
    );
    await createToken(user);
    expect(await screen.findByRole("alert")).toHaveTextContent("You already have 10 active tokens. Revoke one first.");
    expect(screen.queryByText("Name must be 1 to 60 characters.")).not.toBeInTheDocument();
  });

  test("lists tokens with masked names, and marks expired ones", async () => {
    listed([
      token({ lastUsedAt: "2026-12-30T10:00:00Z" }),
      token({ id: "token-2", name: "Old agent", tokenHint: "c3d4", expiresAt: "2026-01-01T00:00:00Z" }),
    ]);
    renderPage();

    const table = await screen.findByRole("table", { name: "Access tokens" });
    const active = within(table).getByRole("row", { name: /a1b2/ });
    const expired = within(table).getByRole("row", { name: /c3d4/ });
    expect(within(active).getByText("Laptop agent")).toHaveAttribute("data-private", "");
    expect(within(active).getByText("iskw_…a1b2")).toBeInTheDocument();
    expect(within(active).queryByText("Never")).not.toBeInTheDocument();
    expect(within(expired).getByText("Never")).toBeInTheDocument();
    expect(within(expired).getByText(/^Expired/)).toBeInTheDocument();
    expect(within(active).queryByText(/^Expired/)).not.toBeInTheDocument();
    expect(attributeText()).not.toMatch(/Laptop agent|Old agent/);
  });

  test("revoking asks first, then reloads the list", async () => {
    listed([token()]);
    const user = userEvent.setup();
    renderPage();

    await user.click(await screen.findByRole("button", { name: "Revoke iskw_…a1b2" }));
    const dialog = screen.getByRole("dialog");
    expect(within(dialog).getByText("Laptop agent")).toHaveAttribute("data-private", "");
    expect(api.revokeAccessToken).not.toHaveBeenCalled();

    listed([]);
    await user.click(within(dialog).getByRole("button", { name: "Revoke token" }));
    expect(api.revokeAccessToken).toHaveBeenCalledWith("token-1");
    expect(await screen.findByText("No tokens yet.")).toBeInTheDocument();
  });

  test("revoking the token on screen takes it off screen", async () => {
    const user = userEvent.setup();
    renderPage();
    await screen.findByText("No tokens yet.");
    listed([token()]);
    await createToken(user);
    await screen.findByText(TOKEN);

    await user.click(await screen.findByRole("button", { name: "Revoke iskw_…a1b2" }));
    await user.click(screen.getByRole("button", { name: "Revoke token" }));
    await waitFor(() => expect(screen.queryByText(TOKEN)).not.toBeInTheDocument());
  });

  test("a token that is already gone just reloads; another failure is shown", async () => {
    listed([token()]);
    const user = userEvent.setup();
    renderPage();

    api.revokeAccessToken.mockRejectedValueOnce(new ApiError(500, { code: "internal", message: "Could not revoke." }));
    await user.click(await screen.findByRole("button", { name: "Revoke iskw_…a1b2" }));
    await user.click(screen.getByRole("button", { name: "Revoke token" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not revoke.");

    listed([]);
    api.revokeAccessToken.mockRejectedValueOnce(new ApiError(404, { code: "not_found", message: "Not found." }));
    await user.click(screen.getByRole("button", { name: "Revoke iskw_…a1b2" }));
    await user.click(screen.getByRole("button", { name: "Revoke token" }));
    expect(await screen.findByText("No tokens yet.")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  test("with MCP off, explains it and still lets tokens be revoked", async () => {
    listed([token()], false);
    renderPage();

    expect(await screen.findByText("The operator of this instance has turned agent access off.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Create token" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revoke iskw_…a1b2" })).toBeEnabled();
  });

  test("a failed load can be retried", async () => {
    api.listAccessTokens.mockRejectedValueOnce(new ApiError(503, { code: "x", message: "Down for now." }));
    const user = userEvent.setup();
    renderPage();

    expect(await screen.findByRole("alert")).toHaveTextContent("Down for now.");
    expect(screen.queryByRole("button", { name: "Create token" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("No tokens yet.")).toBeInTheDocument();
  });
});

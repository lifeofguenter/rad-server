import { ApiError } from "@/lib/api";

/** Passkeys belong to a host name, and browsers only offer them there and over HTTPS. */
export function canUsePasskeys(host: string | null | undefined): host is string {
  return (
    !!host &&
    window.isSecureContext &&
    window.location.hostname === host &&
    typeof PublicKeyCredential === "function" &&
    "parseCreationOptionsFromJSON" in PublicKeyCredential
  );
}

/** What the server sends for `navigator.credentials`. */
type Options<T> = { publicKey: T };

async function ask(question: () => Promise<Credential | null>): Promise<unknown> {
  try {
    const credential = await question();
    if (credential) return (credential as PublicKeyCredential).toJSON();
  } catch (error) {
    if (!(error instanceof DOMException)) throw error;
    if (error.name === "InvalidStateError") {
      throw new ApiError(0, { message: "This device has a passkey already", fields: {} });
    }
  }
  // Browsers do not say whether somebody cancelled, waited too long or has none.
  throw new ApiError(0, { message: "No passkey was used", fields: {} });
}

export const createPasskey = ({ publicKey }: Options<PublicKeyCredentialCreationOptionsJSON>) =>
  ask(() =>
    navigator.credentials.create({
      publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(publicKey),
    }),
  );

export const askForPasskey = ({ publicKey }: Options<PublicKeyCredentialRequestOptionsJSON>) =>
  ask(() =>
    navigator.credentials.get({
      publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(publicKey),
    }),
  );

export type CreationOptions = Options<PublicKeyCredentialCreationOptionsJSON>;
export type RequestOptions = Options<PublicKeyCredentialRequestOptionsJSON>;

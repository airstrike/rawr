//! Admitted monomorphic method plan.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Plan {
    receiver: rawr_identity::ownership::Receiver,
    signature: super::signature::Signature,
}

impl Plan {
    pub(crate) const fn new(
        receiver: rawr_identity::ownership::Receiver,
        signature: super::signature::Signature,
    ) -> Self {
        Self {
            receiver,
            signature,
        }
    }

    #[must_use]
    pub const fn receiver(&self) -> rawr_identity::ownership::Receiver {
        self.receiver
    }

    #[must_use]
    pub const fn signature(&self) -> &super::signature::Signature {
        &self.signature
    }
}

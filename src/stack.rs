//! The Stack: the member's queue of classes to take next, one per account.
//!
//! Every write is read back, and a write the Stack does not show is
//! [`Error::NotReflected`]: the gateway reports success for writes it
//! ignored (ADR-0001 §7). The Stack's counters read zero both for an empty
//! Stack and for a write that missed, so only the class list is evidence.

use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::Error;
use crate::classes::Ride;
use crate::client::Client;
use crate::ids::{ClassToken, RideId};

const STACK_FIELDS: &str = "numClasses totalTime userStack { stackedClassList { pelotonClassId } }";

/// The member's Stack, in play order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Stack {
    /// The stacked classes, first to play first.
    pub classes: Vec<ClassToken>,
    /// The gateway's count of classes. Not evidence of anything: it reads
    /// zero for a write that missed, too.
    pub num_classes: Option<u32>,
    /// The gateway's total length of the Stack.
    pub total_time: Option<u64>,
}

impl Stack {
    /// The stacked classes' ids, in play order.
    #[must_use]
    pub fn ride_ids(&self) -> Vec<&RideId> {
        self.classes.iter().map(ClassToken::ride_id).collect()
    }

    /// Whether `ride` is in the Stack.
    #[must_use]
    pub fn contains(&self, ride: &RideId) -> bool {
        self.classes.iter().any(|token| token.ride_id() == ride)
    }
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct WireStack {
    num_classes: Option<u32>,
    total_time: Option<u64>,
    user_stack: Option<UserStack>,
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct UserStack {
    #[serde(default)]
    stacked_class_list: Vec<Stacked>,
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct Stacked {
    peloton_class_id: ClassToken,
}

impl From<WireStack> for Stack {
    fn from(wire: WireStack) -> Self {
        Self {
            classes: wire
                .user_stack
                .map(|stack| {
                    stack
                        .stacked_class_list
                        .into_iter()
                        .map(|s| s.peloton_class_id)
                        .collect()
                })
                .unwrap_or_default(),
            num_classes: wire.num_classes,
            total_time: wire.total_time,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all(deserialize = "camelCase"))]
struct ViewData {
    view_user_stack: WireStack,
}

/// Mutation answers are not used as evidence, so their shape is not
/// checked beyond being GraphQL data.
#[derive(Deserialize)]
struct Ignored {}

/// The class ids, as an error summary: ids name public classes, nothing
/// personal.
fn describe(ids: &[&RideId]) -> String {
    let ids: Vec<&str> = ids.iter().map(|id| id.as_str()).collect();
    format!("[{}]", ids.join(", "))
}

impl Client {
    /// The member's Stack.
    ///
    /// # Errors
    ///
    /// As [`Client::get_json`]; [`Error::GraphQl`] if the gateway answers
    /// with errors; [`Error::Decode`] if a stacked class's token does not
    /// parse.
    pub async fn stack(&self) -> Result<Stack, Error> {
        let data: ViewData = self
            .graphql(
                "ViewUserStack",
                &format!("query ViewUserStack {{ viewUserStack {{ {STACK_FIELDS} }} }}"),
                json!({}),
            )
            .await?;
        Ok(data.view_user_stack.into())
    }

    /// Empties the Stack, and checks that it is empty.
    ///
    /// # Errors
    ///
    /// [`Error::NotReflected`] if the Stack still holds classes afterwards;
    /// otherwise as [`Client::stack`].
    pub async fn clear_stack(&self) -> Result<(), Error> {
        self.send_modify(&[]).await?;
        let stack = self.stack().await?;
        if stack.classes.is_empty() {
            Ok(())
        } else {
            Err(Error::NotReflected {
                expected: "an empty Stack".to_owned(),
                found: describe(&stack.ride_ids()),
            })
        }
    }

    /// Adds one class to the Stack, and checks that the Stack holds it.
    /// Returns the Stack as read back.
    ///
    /// # Errors
    ///
    /// [`Error::NotReflected`] if the Stack does not hold the class
    /// afterwards; otherwise as [`Client::stack`].
    pub async fn add_to_stack(&self, class: &ClassToken) -> Result<Stack, Error> {
        self.send_add(class).await?;
        let stack = self.stack().await?;
        if stack.ride_ids().contains(&class.ride_id()) {
            Ok(stack)
        } else {
            Err(Error::NotReflected {
                expected: format!("{} in the Stack", class.ride_id()),
                found: describe(&stack.ride_ids()),
            })
        }
    }

    /// Replaces the Stack with `classes`, in play order: empties it, adds
    /// each class (adding appends), and checks that the Stack holds exactly
    /// these, in this order. Returns the Stack as read back. An empty slice
    /// empties the Stack.
    ///
    /// Not one `modifyStack` with the whole list: the gateway silently
    /// ignores a list of more than one class (`docs/gateway.md`). So it is
    /// not atomic either: a failure part-way leaves the Stack part-built,
    /// and the error says so.
    ///
    /// # Errors
    ///
    /// [`Error::NotReflected`] if the Stack does not hold exactly
    /// `classes` afterwards; otherwise as [`Client::stack`].
    pub async fn set_stack(&self, classes: &[ClassToken]) -> Result<Stack, Error> {
        self.send_modify(&[]).await?;
        for class in classes {
            self.send_add(class).await?;
        }
        let stack = self.stack().await?;
        let wanted: Vec<&RideId> = classes.iter().map(ClassToken::ride_id).collect();
        if stack.ride_ids() == wanted {
            Ok(stack)
        } else {
            Err(Error::NotReflected {
                expected: describe(&wanted),
                found: describe(&stack.ride_ids()),
            })
        }
    }

    /// Takes `ride` out of the Stack, keeping the other classes in order,
    /// and checks the result. Returns the Stack as read back.
    ///
    /// Reads the Stack and writes it back whole, so a change made on the
    /// bike in between is overwritten. If the class is stacked more than
    /// once, every copy goes.
    ///
    /// # Errors
    ///
    /// [`Error::NotFound`] if `ride` is not in the Stack; otherwise as
    /// [`Client::set_stack`].
    pub async fn remove_from_stack(&self, ride: &RideId) -> Result<Stack, Error> {
        let stack = self.stack().await?;
        if !stack.contains(ride) {
            return Err(Error::NotFound);
        }
        let kept: Vec<ClassToken> = stack
            .classes
            .into_iter()
            .filter(|token| token.ride_id() != ride)
            .collect();
        self.set_stack(&kept).await
    }

    /// The stacked classes in full, in play order: the Stack, then each
    /// class's details. One request per class after the first.
    ///
    /// # Errors
    ///
    /// As [`Client::stack`] and [`Client::class_details`].
    pub async fn stacked_classes(&self) -> Result<Vec<Ride>, Error> {
        let stack = self.stack().await?;
        let mut rides = Vec::with_capacity(stack.classes.len());
        for token in &stack.classes {
            rides.push(self.class_details(token.ride_id()).await?.ride);
        }
        Ok(rides)
    }

    /// `modifyStack`. Only ever sent with no class or one: a longer list is
    /// ignored by the gateway.
    async fn send_modify(&self, classes: &[ClassToken]) -> Result<(), Error> {
        let list: Vec<&str> = classes.iter().map(ClassToken::as_str).collect();
        let _: Ignored = self
            .graphql(
                "ModifyStack",
                &format!(
                    "mutation ModifyStack($input: ModifyStackInput!) \
                     {{ modifyStack(input: $input) {{ {STACK_FIELDS} }} }}"
                ),
                json!({ "input": { "pelotonClassIdList": list } }),
            )
            .await?;
        Ok(())
    }

    async fn send_add(&self, class: &ClassToken) -> Result<(), Error> {
        let _: Ignored = self
            .graphql(
                "AddClassToStack",
                &format!(
                    "mutation AddClassToStack($input: AddClassToStackInput!) \
                     {{ addClassToStack(input: $input) {{ {STACK_FIELDS} }} }}"
                ),
                json!({ "input": { "pelotonClassId": class.as_str() } }),
            )
            .await?;
        Ok(())
    }
}

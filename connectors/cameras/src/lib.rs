//! Traffic and road-weather cameras that authorities publish themselves for everybody.
//!
//! Only the list is read here: where a camera stands, what it is called, and where its operator
//! puts the current picture. The core fetches a picture when somebody opens a camera. Videos and
//! earlier pictures are left out, although some operators offer them.

mod california;
mod finland;
mod london;
mod new_york;
mod shared;
mod singapore;

pub use california::CaliforniaCameras;
pub use finland::FinlandRoadCameras;
pub use london::LondonCameras;
pub use new_york::NycCameras;
pub use singapore::SingaporeCameras;

#![allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables)]
#![allow(non_upper_case_globals, non_snake_case, unused_imports)]

macro_rules! wayland_protocol {
    ($path:expr, [$($imports:path),*]) => {
        pub mod generated {
            #![allow(dead_code, non_camel_case_types, unused_unsafe, unused_variables)]
            #![allow(non_upper_case_globals, non_snake_case, unused_imports)]

            pub mod client {
                use wayland_client;
                use wayland_client::protocol::*;
                $(use $imports::{client::*};)*

                pub mod __interfaces {
                    use wayland_client::protocol::__interfaces::*;
                    $(use $imports::{client::__interfaces::*};)*
                    wayland_scanner::generate_interfaces!($path);
                }
                use self::__interfaces::*;

                wayland_scanner::generate_client_code!($path);
            }
        }
        pub use self::generated::client;
    };
}

pub mod workspace {
    pub mod v1 {
        wayland_protocol!("protocols/cosmic-workspace-unstable-v1.xml", []);
    }
}

pub mod toplevel_management {
    pub mod v1 {
        wayland_protocol!(
            "protocols/cosmic-toplevel-management-unstable-v1.xml",
            [
                crate::protocols::toplevel_info::v1,
                crate::protocols::workspace::v1,
                wayland_protocols::ext::workspace::v1
            ]
        );
    }
}

pub mod toplevel_info {
    pub mod v1 {
        wayland_protocol!(
            "protocols/cosmic-toplevel-info-unstable-v1.xml",
            [
                crate::protocols::workspace::v1,
                wayland_protocols::ext::foreign_toplevel_list::v1,
                wayland_protocols::ext::workspace::v1
            ]
        );
    }
}

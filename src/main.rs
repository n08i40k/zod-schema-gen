mod schema;

use crate::schema::{
    serialize, Directive, ImportDirective, OverrideDirective, Profile, SkipDirective,
};
use protobuf_ast_parser::parse;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn dir_walker(path: impl Into<PathBuf>) -> Vec<PathBuf> {
    let mut paths = Vec::<PathBuf>::new();

    let dir = std::fs::read_dir(path.into()).expect("Failed to read dir");

    for entry in dir.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };

        if file_type.is_dir() {
            paths.append(&mut dir_walker(entry.path()));
            continue;
        }

        if file_type.is_file() && entry.path().extension() == Some(OsStr::new("proto")) {
            paths.push(entry.path());
        }
    }

    paths
}

struct CliOptions {
    proto_dir: PathBuf,

    profile: Profile,
    selected_profile_name: Option<String>,

    out_dir: Option<PathBuf>,
    flat_paths: bool,
}

fn parse_args() -> CliOptions {
    let mut args = env::args().skip(1).peekable();

    let mut directives = Vec::<Directive>::new();
    let mut proto_dir = PathBuf::from("./proto");
    let mut selected_profile_name: Option<String> = None;
    let mut out_dir: Option<PathBuf> = None;
    let mut flat_paths = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--proto-dir" => {
                let Some(dir) = args.next() else {
                    fail_with_usage("Missing value for --proto-dir");
                };
                proto_dir = PathBuf::from(dir);
            }
            "--out-dir" => {
                let Some(dir) = args.next() else {
                    fail_with_usage("Missing value for --out-dir");
                };
                out_dir = Some(PathBuf::from(dir));
            }
            "--flat-paths" => {
                flat_paths = true;
            }
            "--profile" => {
                let Some(name) = args.next() else {
                    fail_with_usage("Missing value for --profile");
                };
                selected_profile_name = Some(name);
            }
            "--skip-msg" => {
                let Some(value) = args.next() else {
                    fail_with_usage("Missing value for --skip-msg");
                };
                directives.push(Directive::Skip(SkipDirective::Message {
                    ident: value.to_string(),
                }));
            }
            "--skip-rpc" => {
                let Some(value) = args.next() else {
                    fail_with_usage("Missing value for --skip-rpc");
                };

                let Some((service, rpc)) = value.split_once(':') else {
                    fail_with_usage("Incorrect value for --skip-rpc");
                };

                directives.push(Directive::Skip(SkipDirective::Rpc {
                    service: service.to_string(),
                    rpc: rpc.to_string(),
                }));
            }
            "--override" => {
                let Some(value) = args.next() else {
                    fail_with_usage("Missing type for --override");
                };

                let Some((ident, target_ident)) = value.split_once(':') else {
                    fail_with_usage("Incorrect value for --override");
                };

                directives.push(Directive::Override(OverrideDirective {
                    ident: ident.to_string(),
                    target_ident: target_ident.to_string(),
                }));
            }
            "--import" => {
                let Some(value) = args.next() else {
                    fail_with_usage("Missing type for --import");
                };

                let Some((ident, module_path)) = value.split_once(':') else {
                    fail_with_usage("Incorrect value for --import");
                };

                directives.push(Directive::Import(ImportDirective {
                    ident: ident.to_string(),
                    module_path: module_path.to_string(),
                }));
            }
            "--help" | "-h" => {
                print_usage();
                std::process::exit(0);
            }
            other => {
                eprintln!("Unknown argument: {other}");
                print_usage();
                std::process::exit(1);
            }
        }
    }

    CliOptions {
        proto_dir,
        profile: Profile {
            name: None,
            directives: directives.into_boxed_slice(),
        },
        selected_profile_name,
        out_dir,
        flat_paths,
    }
}

fn print_usage() {
    eprintln!(
        "Usage: web-schema-gen [options]\n\n\
         Options:\n\
         --proto-dir <path>                 Root directory with .proto files (default: ./proto)\n\
         --out-dir <path>                   Output directory for generated files (default: alongside proto)\n\
         --flat-paths                       Replace nested folders with dots inside output directory\n\
         --profile <name>                   Profile name to use from comments\n\
         --skip-msg <ident>                 Skip schema generation for a message (can be repeated)\n\
         --skip-rpc <service>:<rpc>         Skip schema generation for a specific rpc (can be repeated)\n\
         --override <ident>:<replace by>    Override type with custom zod expr (can be repeated)\n\
         --import <ident>:<module path>     Import schema for external type (can be repeated)\n\
         --unwrap <ident>                   Unwrap message if it contains only one field (can be repeated)\n"
    );
}

fn fail_with_usage(message: &str) -> ! {
    eprintln!("{message}");
    print_usage();
    std::process::exit(1);
}

fn build_output_path(
    path: &Path,
    proto_root: &Path,
    out_dir: Option<&Path>,
    flat_paths: bool,
) -> PathBuf {
    if let Some(dir) = out_dir {
        let relative = path.strip_prefix(proto_root).unwrap_or(path);

        return if flat_paths {
            let mut relative_ts = relative.to_path_buf();
            relative_ts.set_extension("ts");

            let flat_name = relative_ts
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, ".");

            dir.join(flat_name)
        } else {
            let mut relative_ts = relative.to_path_buf();
            relative_ts.set_extension("ts");

            dir.join(relative_ts)
        };
    }

    let mut output_path = path.to_path_buf();
    output_path.set_extension("ts");
    output_path
}

fn main() {
    let options = parse_args();

    let paths = dir_walker(&options.proto_dir);

    for path in paths.clone() {
        let data = fs::read_to_string(&path).expect("Unable to read file");

        let ast = parse(&data).expect("Failed to parse file");
        let output = serialize(
            &path,
            &ast,
            &options.profile,
            options.selected_profile_name.clone(),
        )
        .expect("Failed to serialize");

        let output_path = build_output_path(
            &path,
            &options.proto_dir,
            options.out_dir.as_deref(),
            options.flat_paths,
        );

        fs::write(&output_path, &output).expect("Unable to write");
    }

    println!("Generated schemas for {} file(s)", paths.len());
}

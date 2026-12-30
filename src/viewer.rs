//! The shader preview: renders the edited shader with its uniforms.

mod pipeline;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use iced::widget::shader::{self, Viewport};
use iced::widget::{container, row, scrollable, stack, text};
use iced::{Element, Fill, Rectangle, mouse, wgpu};

use crate::control::icon::{self, icon};
use crate::core::Program;
use crate::core::program::Module;
use crate::theme;

pub struct State {
    compiled: Arc<Compiled>,
    /// The uniforms package of the program `compiled` came from.
    package: String,
    /// Whether the last loaded program has the layout of `compiled`, so its values can be shown
    /// with it even when it doesn't compile.
    layout_matches: bool,
    // Set on every change and cleared by the pipeline once it shows the last
    // one, keeping frames coming until then
    waiting: Arc<AtomicBool>,
    /// Why the last loaded program doesn't run, in one line, until one does.
    error: Option<String>,
    /// Whether `error` is no fault of a shader: there is none to run yet.
    is_waiting: bool,
}

impl State {
    pub fn new(program: &Program) -> Self {
        let (compiled, package, error) = match compile(program).1 {
            Ok(compiled) => (compiled, program.uniforms_package(), None),
            Err(error) => (
                Compiled::default(),
                Program::default().uniforms_package(),
                Some(error),
            ),
        };

        Self {
            layout_matches: package == program.uniforms_package(),
            compiled: Arc::new(compiled),
            package,
            waiting: Arc::new(AtomicBool::new(true)),
            error,
            is_waiting: false,
        }
    }

    /// Shows `program` from the next frame on. A program that doesn't compile leaves the last
    /// one showing, with `program`'s values when its layout is the same.
    ///
    /// Returns the folder's modules the program reads, or `None` when wesl couldn't tell because
    /// it failed: then any module could be one it would read.
    pub fn load(&mut self, program: &Program) -> Option<BTreeSet<Module>> {
        self.is_waiting = false;
        let package = program.uniforms_package();
        let (read, result) = compile(program);
        match result {
            Ok(compiled) => {
                self.compiled = Arc::new(compiled);
                self.package = package;
                self.layout_matches = true;
                self.error = None;
                self.waiting.store(true, Ordering::Relaxed);
            }
            Err(error) => {
                tracing::debug!("the shader doesn't compile: {error}");
                self.error = Some(error);
                self.layout_matches = package == self.package;
                self.set_values(program.bytes());
            }
        }
        read
    }

    /// Keeps the last program showing and reports `error` until a program runs. New values wait
    /// for that program too, since their layout may differ from the one showing.
    pub fn fail(&mut self, error: String) {
        self.error = Some(error);
        self.is_waiting = false;
        self.layout_matches = false;
    }

    /// Keeps the last program showing and says why there is no program to run yet.
    pub fn wait(&mut self, reason: String) {
        self.fail(reason);
        self.is_waiting = true;
    }

    /// Shows new uniform values with the current program, without compiling. Ignored while the
    /// last loaded program's layout differs from the one showing.
    pub fn set_values(&mut self, uniforms: Vec<u8>) {
        if !self.layout_matches || self.compiled.uniforms == uniforms {
            return;
        }
        self.compiled = Arc::new(Compiled {
            wgsl: Arc::clone(&self.compiled.wgsl),
            uniforms,
        });
        self.waiting.store(true, Ordering::Relaxed);
    }

    /// The program that shows.
    #[cfg(test)]
    pub fn wgsl(&self) -> &str {
        &self.compiled.wgsl
    }

    /// Why the shader doesn't run, in one line.
    #[cfg(test)]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// The preview, below a banner saying why it doesn't follow the shader when it doesn't.
    pub fn view<Message: 'static>(&self) -> Element<'_, Message> {
        let banner = self.error.as_deref().map(|error| {
            let mark = if self.is_waiting {
                icon(icon::INFO)
            } else {
                icon(icon::ERROR).style(text::danger)
            };
            let message = scrollable(
                text(error)
                    .width(Fill)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .spacing(4)
            .height(iced::Shrink.max(120));
            container(
                container(row![mark, message].spacing(8))
                    .padding(8)
                    .style(theme::floating),
            )
            .padding(8)
        });
        stack![shader::Shader::new(self).width(Fill).height(Fill)]
            .push(banner)
            .into()
    }
}

impl<Message> shader::Program<Message> for State {
    type State = ();
    type Primitive = Primitive;

    fn update(
        &self,
        _state: &mut Self::State,
        _event: &iced::Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<shader::Action<Message>> {
        self.waiting
            .load(Ordering::Relaxed)
            .then(shader::Action::request_redraw)
    }

    fn draw(
        &self,
        _state: &Self::State,
        _cursor: mouse::Cursor,
        _bounds: Rectangle,
    ) -> Self::Primitive {
        Primitive {
            compiled: self.compiled.clone(),
            waiting: self.waiting.clone(),
        }
    }
}

#[derive(Debug)]
pub struct Primitive {
    compiled: Arc<Compiled>,
    waiting: Arc<AtomicBool>,
}

/// What the GPU needs from a program, computed once per change instead of every frame.
#[derive(Debug)]
struct Compiled {
    wgsl: Arc<str>,
    uniforms: Vec<u8>,
}

/// Compiles `program` and checks the result as the GPU will, so a program the device would reject
/// is reported instead of silently not showing. Errors are one line, in the shader's own names,
/// after the file they come from when the program knows it.
///
/// Also returns the modules wesl read, whenever wesl compiled the program.
fn compile(program: &Program) -> (Option<BTreeSet<Module>>, Result<Compiled, String>) {
    match program.compile() {
        Ok(compiled) => (Some(compiled.read), validate(program, compiled.wgsl)),
        Err(error) => {
            let error = error.to_string();
            let line = error
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or_default();
            (
                None,
                Err(line.strip_prefix("error: ").unwrap_or(line).to_owned()),
            )
        }
    }
}

/// Checks `wgsl`, compiled from `program`, as the GPU will.
fn validate(program: &Program, wgsl: String) -> Result<Compiled, String> {
    let located = |(text, file): (String, Option<crate::core::folder::Path>)| match file {
        Some(file) => format!("{file}: {text}"),
        None => text,
    };

    let module = naga::front::wgsl::parse_str(&wgsl)
        .map_err(|error| located(program.unmangle(error.message())))?;
    // A device created without optional features validates with the default capabilities.
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::default(),
    )
    .validate(&module)
    .map_err(|error| {
        let error = error.into_inner();
        let mut cause: &dyn std::error::Error = &error;
        while let Some(source) = cause.source() {
            cause = source;
        }
        located(program.unmangle(&cause.to_string()))
    })?;

    Ok(Compiled {
        wgsl: wgsl.into(),
        uniforms: program.bytes(),
    })
}

impl Default for Compiled {
    /// The default program, which always compiles.
    fn default() -> Self {
        let program = Program::default();
        Self {
            wgsl: program
                .compile()
                .expect("invariant: the default program compiles")
                .wgsl
                .into(),
            uniforms: program.bytes(),
        }
    }
}

impl shader::Primitive for Primitive {
    type Pipeline = pipeline::Pipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _bounds: &Rectangle,
        _viewport: &Viewport,
    ) {
        pipeline.prepare(device, queue, self.compiled.clone());
        self.waiting.store(pipeline.is_waiting(), Ordering::Relaxed);
    }

    fn draw(&self, pipeline: &Self::Pipeline, render_pass: &mut wgpu::RenderPass<'_>) -> bool {
        pipeline.draw(render_pass)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::State;
    use crate::core::folder::Path;
    use crate::core::uniform::Type;
    use crate::core::{Program, Project, Uniforms};

    const READS_RADIUS: &str = "import uniforms::customs;\n\
        fn mainBulin(pixel: bulin::Pixel) -> vec4<f32> {\n\
            return vec4<f32>(customs.radius);\n\
        }\n";

    fn radius(value: f32) -> Uniforms {
        let mut uniforms = Uniforms::default();
        uniforms.add("radius", Type::Float(value)).unwrap();
        uniforms
    }

    #[test]
    fn the_default_and_sample_programs_run() {
        super::compile(&Program::default()).1.unwrap();

        for json in [
            include_str!("../assets/test_project.bulin"),
            include_str!("../assets/test_project_2.bulin"),
        ] {
            let project = Project::from_json(json).unwrap();
            let program = Program::project(
                project.shader,
                project.uniforms,
                project.clock.map(|clock| clock.seconds()),
            );
            super::compile(&program).1.unwrap();
        }
    }

    #[test]
    fn a_broken_shader_is_reported_until_one_compiles() {
        let mut viewer = State::new(&Program::default());
        let broken = Program::project("fn mainBulin(", Uniforms::default(), None);

        assert_eq!(
            viewer.load(&broken),
            None,
            "wesl read nothing it could tell"
        );
        let error = viewer.error().expect("a broken shader is reported");
        assert!(error.contains("unexpected end of file"), "{error}");
        assert!(!error.starts_with("error:"), "{error}");

        viewer.load(&Program::default());
        assert_eq!(viewer.error(), None);
    }

    #[test]
    fn new_values_keep_the_compiled_program() {
        let mut viewer = State::new(&Program::project(READS_RADIUS, radius(1.0), None));
        let wgsl = Arc::clone(&viewer.compiled.wgsl);

        viewer.set_values(crate::core::program::bytes(None, &radius(2.0)));

        assert!(Arc::ptr_eq(&wgsl, &viewer.compiled.wgsl));
        assert_eq!(viewer.compiled.uniforms, 2.0f32.to_le_bytes());
    }

    #[test]
    fn values_still_show_while_the_shader_is_broken() {
        let mut viewer = State::new(&Program::project(READS_RADIUS, radius(1.0), None));

        viewer.load(&Program::project("fn mainBulin(", radius(1.0), None));
        viewer.set_values(crate::core::program::bytes(None, &radius(2.0)));

        assert!(viewer.error().is_some());
        assert_eq!(viewer.compiled.uniforms, 2.0f32.to_le_bytes());
    }

    #[test]
    fn values_of_another_layout_wait_for_a_compiling_shader() {
        let mut viewer = State::new(&Program::project(READS_RADIUS, radius(1.0), None));

        viewer.load(&Program::project("fn mainBulin(", radius(1.0), Some(5.0)));
        viewer.set_values(crate::core::program::bytes(Some(6.0), &radius(2.0)));

        assert_eq!(viewer.compiled.uniforms, 1.0f32.to_le_bytes());
    }

    #[test]
    fn only_a_shader_at_fault_counts_as_broken() {
        let mut viewer = State::new(&Program::project(READS_RADIUS, radius(1.0), None));

        viewer.wait("Loading the folder…".to_owned());
        assert!(viewer.is_waiting);

        viewer.load(&Program::project("fn mainBulin(", radius(1.0), None));
        assert!(viewer.error().is_some() && !viewer.is_waiting);
    }

    #[test]
    fn fixing_the_shader_clears_the_error() {
        let mut viewer = State::new(&Program::project(READS_RADIUS, radius(1.0), None));

        viewer.load(&Program::project("fn mainBulin(", radius(1.0), None));
        viewer.load(&Program::project(READS_RADIUS, radius(1.0), None));

        assert_eq!(viewer.error(), None);
    }

    #[test]
    fn errors_only_the_gpu_would_catch_are_reported() {
        let mut viewer = State::new(&Program::project(READS_RADIUS, radius(1.0), None));
        let good = Arc::clone(&viewer.compiled.wgsl);

        for source in [
            READS_RADIUS.replace("customs.radius", "customs.nope"),
            READS_RADIUS.replace("vec4<f32>(customs.radius)", "1.0"),
        ] {
            viewer.load(&Program::project(source, radius(1.0), None));

            let error = viewer.error().expect("the GPU would reject this shader");
            assert!(!error.contains("package_shader_"), "{error}");
            assert!(!error.contains('['), "{error}");
            assert!(Arc::ptr_eq(&good, &viewer.compiled.wgsl));
        }
    }

    #[test]
    fn a_naga_error_names_a_file() {
        let main = "import package::lib::value;\n\
            fn mainBulin(pixel: bulin::Pixel) -> vec4<f32> {\n\
                return vec4<f32>(value());\n\
            }\n";
        let lib = "struct Sample { a: f32 }\n\
            fn value() -> f32 {\n\
                let sample: Sample = 1.0;\n\
                return sample.a;\n\
            }\n";
        let sources = [("main.wesl", main), ("lib.wesl", lib)]
            .into_iter()
            .map(|(file, source)| (Path::new(file).unwrap(), source.to_owned()))
            .collect();
        let program = Program::folder(
            Arc::new(sources),
            None,
            &Path::new("main.wesl").unwrap(),
            Uniforms::default(),
            None,
        )
        .unwrap();
        let mut viewer = State::new(&Program::default());

        let read = viewer.load(&program).expect("wesl compiled the program");

        let error = viewer.error().expect("the GPU would reject this shader");
        assert_eq!(read.len(), 2, "{read:?}");
        assert!(error.starts_with("lib.wesl: "), "{error}");
        assert!(!error.contains("package_lib_"), "{error}");
    }

    #[test]
    fn shaders_are_checked_by_the_naga_wgpu_uses() {
        let _: fn(naga::Module) -> iced::wgpu::naga::Module = |module| module;
    }

    #[test]
    fn every_name_a_uniform_can_take_runs_on_the_gpu() {
        let uniforms = Uniforms::default();
        for word in naga::keywords::wgsl::RESERVED {
            assert!(uniforms.check(word).is_err(), "`{word}` must be refused");
        }

        let mut uniforms = Uniforms::default();
        let names = ["vec3", "color", "time2", "f32", "position", "uv", "_x"];
        for name in names {
            uniforms.add(name, Type::Float(1.0)).unwrap();
        }
        let reads = names
            .iter()
            .map(|name| format!("customs.{name}"))
            .collect::<Vec<_>>()
            .join(" + ");
        let source = format!(
            "import uniforms::customs;\n\
             fn mainBulin(pixel: bulin::Pixel) -> vec4<f32> {{\n\
                 return vec4<f32>({reads});\n\
             }}\n"
        );
        super::compile(&Program::project(source, uniforms, Some(0.0)))
            .1
            .unwrap();
    }
}

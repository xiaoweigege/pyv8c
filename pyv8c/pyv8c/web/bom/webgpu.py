"""WebGPU objects: the adapter, its features and limits, and the device it hands out.

Chrome reports these from the same GPU facts the profile carries (``gpu.adapter``),
so a page that queries ``navigator.gpu`` sees the reference machine's adapter.
"""
from __future__ import annotations

import ast
import math
import operator
import re

from pyv8c import pyv8

from ...idl import interface
from ...foundation.arguments import (
    MISSING,
    IdlArgumentError,
    boolean,
    dictionary,
    dom_string,
    is_nullish,
    missing_error,
    number,
    sequence,
)
from ...foundation.environment import environment_of
from ..dom.events import EventTarget
from ..page_errors import dom_exception
from .utils import promise_receiver_error, settled

#: The WGSL extensions Chrome reports, which the feature list is measured from.
_WGSL_LANGUAGE_FEATURES = (
    "packed_4x8_integer_dot_product", "subgroup_uniformity",
    "immediate_address_space", "linear_indexing", "subgroup_id",
    "readonly_and_readwrite_storage_textures", "swizzle_assignment",
    "unrestricted_pointer_parameters", "buffer_view", "pointer_composite_access",
    "texture_formats_tier1", "texture_and_sampler_let",
    "uniform_buffer_standard_layout",
)

#: What chrome-win64 154's adapter reports; captured from a real context.
_GPU_ADAPTER_FEATURES = (
    "depth32float-stencil8", "rg11b10ufloat-renderable", "texture-formats-tier1",
    "bgra8unorm-storage", "texture-compression-bc", "dual-source-blending",
    "core-features-and-limits", "float32-filterable", "indirect-first-instance",
    "float32-blendable", "depth-clip-control", "texture-compression-bc-sliced-3d",
    "shader-f16", "texture-formats-tier2", "timestamp-query", "clip-distances",
    "primitive-index", "texture-component-swizzle", "subgroups",
)
_GPU_ADAPTER_LIMITS = {
    "maxTextureDimension1D": 16384, "maxTextureDimension2D": 16384,
    "maxTextureDimension3D": 2048, "maxTextureArrayLayers": 2048, "maxBindGroups": 4,
    "maxBindGroupsPlusVertexBuffers": 24, "maxBindingsPerBindGroup": 1000,
    "maxDynamicUniformBuffersPerPipelineLayout": 10,
    "maxDynamicStorageBuffersPerPipelineLayout": 8,
    "maxSampledTexturesPerShaderStage": 48, "maxSamplersPerShaderStage": 16,
    "maxStorageBuffersPerShaderStage": 16, "maxStorageTexturesPerShaderStage": 8,
    "maxUniformBuffersPerShaderStage": 12, "maxUniformBufferBindingSize": 65536,
    "maxStorageBufferBindingSize": 2147483644, "minUniformBufferOffsetAlignment": 256,
    "minStorageBufferOffsetAlignment": 256, "maxVertexBuffers": 8,
    "maxBufferSize": 2147483648, "maxVertexAttributes": 30,
    "maxVertexBufferArrayStride": 2048, "maxInterStageShaderVariables": 28,
    "maxColorAttachments": 8, "maxColorAttachmentBytesPerSample": 128,
    "maxComputeWorkgroupStorageSize": 32768, "maxComputeInvocationsPerWorkgroup": 1024,
    "maxComputeWorkgroupSizeX": 1024, "maxComputeWorkgroupSizeY": 1024,
    "maxComputeWorkgroupSizeZ": 64, "maxComputeWorkgroupsPerDimension": 65535,
    "maxImmediateSize": 64, "maxStorageBuffersInFragmentStage": 16,
    "maxStorageTexturesInFragmentStage": 8, "maxStorageBuffersInVertexStage": 16,
    "maxStorageTexturesInVertexStage": 8,
}
_GPU_ADAPTER_INFO = {
    "vendor": "nvidia", "architecture": "ampere", "device": "", "description": "",
    "subgroupMinSize": 32, "subgroupMaxSize": 32, "isFallbackAdapter": False,
}

#: Chrome 159's default device limits when ``requestDevice`` is called without limits.
_GPU_DEVICE_LIMITS = {
    "maxTextureDimension1D": 8192, "maxTextureDimension2D": 8192,
    "maxTextureDimension3D": 2048, "maxTextureArrayLayers": 256,
    "maxBindGroups": 4, "maxBindGroupsPlusVertexBuffers": 24,
    "maxBindingsPerBindGroup": 1000,
    "maxDynamicUniformBuffersPerPipelineLayout": 8,
    "maxDynamicStorageBuffersPerPipelineLayout": 4,
    "maxSampledTexturesPerShaderStage": 16, "maxSamplersPerShaderStage": 16,
    "maxStorageBuffersPerShaderStage": 8, "maxStorageTexturesPerShaderStage": 4,
    "maxUniformBuffersPerShaderStage": 12, "maxUniformBufferBindingSize": 65536,
    "maxStorageBufferBindingSize": 134217728,
    "minUniformBufferOffsetAlignment": 256, "minStorageBufferOffsetAlignment": 256,
    "maxVertexBuffers": 8, "maxBufferSize": 268435456, "maxVertexAttributes": 16,
    "maxVertexBufferArrayStride": 2048, "maxInterStageShaderVariables": 16,
    "maxColorAttachments": 8, "maxColorAttachmentBytesPerSample": 32,
    "maxComputeWorkgroupStorageSize": 16384,
    "maxComputeInvocationsPerWorkgroup": 256,
    "maxComputeWorkgroupSizeX": 256, "maxComputeWorkgroupSizeY": 256,
    "maxComputeWorkgroupSizeZ": 64, "maxComputeWorkgroupsPerDimension": 65535,
    "maxImmediateSize": 64, "maxStorageBuffersInFragmentStage": 8,
    "maxStorageTexturesInFragmentStage": 4, "maxStorageBuffersInVertexStage": 8,
    "maxStorageTexturesInVertexStage": 4,
}
_GPU_LIMIT_NAMES = tuple(_GPU_ADAPTER_LIMITS)
_GPU_INFO_NAMES = ("vendor", "architecture", "device", "description",
                   "subgroupMinSize", "subgroupMaxSize", "isFallbackAdapter")


@interface('WGSLLanguageFeatures', None)
class WGSLLanguageFeatures:
    """The WGSL extensions this build understands, measured from Chrome.

    Set iteration publishes each extension name as both key and value.
    """

    def __init__(self, names=_WGSL_LANGUAGE_FEATURES, **_):
        self._names = tuple(str(name) for name in names)

    def get_size(self): return len(self._names)

    def fn_has(self, name=MISSING, *_extra):
        if name is MISSING:
            raise missing_error('WGSLLanguageFeatures', 'has', 1, 0, constructor=False)
        return str(dom_string(name)) in self._names

    def __v8_iteration_source__(self):
        items = iter(tuple((name, name) for name in self._names))
        return lambda: next(items, None)


@interface('GPUSupportedFeatures', None)
class GPUSupportedFeatures:
    """The set-like collection Chrome answers for adapter and device features."""

    def __init__(self, features=(), **_):
        self._names = tuple(str(name) for name in features)

    def get_size(self): return len(self._names)

    def fn_has(self, name=MISSING, *_extra):
        if name is MISSING:
            raise missing_error('GPUSupportedFeatures', 'has', 1, 0, constructor=False)
        return str(dom_string(name)) in self._names

    def __v8_iteration_source__(self):
        items = iter(tuple((name, name) for name in self._names))
        return lambda: next(items, None)


@interface('GPUAdapterInfo', None)
class GPUAdapterInfo:
    """The adapter's identity, read from the profile or Chrome's defaults."""

    def __init__(self, info=None, **_):
        source = dict(_GPU_ADAPTER_INFO)
        source.update({key: info[key] for key in _GPU_INFO_NAMES
                       if info is not None and key in info})
        self._info = source


def _info_getter(name):
    def getter(self): return self._info[name]
    getter.__name__ = f"get_{name}"
    return getter


for _name in _GPU_INFO_NAMES:
    setattr(GPUAdapterInfo, f"get_{_name}", _info_getter(_name))


@interface('GPUSupportedLimits', None)
class GPUSupportedLimits:
    """One object per limits set: the adapter's or the device's defaults."""

    def __init__(self, limits=None, **_):
        self._limits = dict(_GPU_ADAPTER_LIMITS if limits is None else limits)


def _limit_getter(name):
    def getter(self): return self._limits.get(name, 0)
    getter.__name__ = f"get_{name}"
    return getter


for _name in _GPU_LIMIT_NAMES:
    setattr(GPUSupportedLimits, f"get_{_name}", _limit_getter(_name))


@interface('GPUQueue', None)
class GPUQueue:
    """The device queue: pages only observe it and ask when submitted work is done."""

    def __init__(self, *, services=None, label="", **_):
        self._services = services
        self._label = str(label)

    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))

    def fn_onSubmittedWorkDone(self, *_extra):
        return settled(self._services, value=pyv8.Undefined)

    def fn_submit(self, command_buffers=MISSING, *_extra):
        if command_buffers is MISSING or is_nullish(command_buffers):
            return None
        for item in sequence(command_buffers):
            command = _unwrap(item)
            if isinstance(command, GPUCommandBuffer):
                command._execute()
        return None
    def fn_writeBuffer(self, *_extra): return None
    def fn_writeTexture(self, *_extra): return None
    def fn_copyExternalImageToTexture(self, *_extra): return None


@interface('GPUDevice', 'EventTarget')
class GPUDevice(EventTarget):
    """A device made by ``GPUAdapter.requestDevice``; its ``lost`` stays pending."""

    def __init__(self, *, features=(), limits=None, adapter_info=None,
                 services=None, **kwargs):
        super().__init__(services=services, **kwargs)
        self._features = GPUSupportedFeatures(features)
        self._limits = GPUSupportedLimits(limits)
        self._adapter_info = GPUAdapterInfo(adapter_info)
        self._queue = GPUQueue(services=services)
        self._label = ""
        self._services = services
        realm = getattr(services, "realm_services", None)
        if realm is not None:
            self._lost, self._settle_lost, _reject_lost = realm.make_promise()
        else:
            self._lost = pyv8.Undefined
            self._settle_lost = None

    def get_features(self): return self._features
    def get_limits(self): return self._limits
    def get_adapterInfo(self): return self._adapter_info
    def get_lost(self): return self._lost
    def get_queue(self): return self._queue
    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))
    def get_onuncapturederror(self): return self._get_handler("onuncapturederror")
    def set_onuncapturederror(self, value): self._set_handler("onuncapturederror", value)

    def fn_destroy(self, *_extra):
        return None

    def fn_pushErrorScope(self, *_extra):
        return settled(self._services, value=pyv8.Undefined)

    def fn_popErrorScope(self, *_extra):
        return settled(self._services, value=pyv8.Null)

    def fn_createTexture(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        width, height, depth = _extent(settings.get("size"), 1)
        return GPUTexture(
            width=width, height=height, depth=depth,
            format=dom_string(settings.get("format", "rgba8unorm")),
            usage=int(number(settings.get("usage", 0))),
            label=dom_string(settings.get("label", "")) if "label" in settings else "",
            services=self._services)

    def fn_createShaderModule(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        return GPUShaderModule(
            code=dom_string(settings.get("code", "")),
            label=dom_string(settings.get("label", "")) if "label" in settings else "")

    def fn_createRenderPipeline(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        vertex = _dict(settings.get("vertex"))
        fragment = _dict(settings.get("fragment"))
        vertex_module = _unwrap(vertex.get("module"))
        fragment_module = _unwrap(fragment.get("module"))
        code = getattr(vertex_module, "_code", "")
        fragment_code = getattr(fragment_module, "_code", code)
        positions = _shader_positions(code)
        color = _shader_color(fragment_code)
        if color is None:
            color = _shader_color(code)
        return GPURenderPipeline(
            vertices=positions, color=color,
            label=dom_string(settings.get("label", "")) if "label" in settings else "")

    def fn_createCommandEncoder(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        return GPUCommandEncoder(
            label=dom_string(settings.get("label", "")) if "label" in settings else "")

    def fn_createBuffer(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        return GPUBuffer(
            size=int(number(settings.get("size", 0))),
            usage=int(number(settings.get("usage", 0))),
            label=dom_string(settings.get("label", "")) if "label" in settings else "",
            services=self._services)


def _dict(value):
    if value is MISSING or is_nullish(value):
        return {}
    return dictionary(value)


def _unwrap(value):
    if isinstance(value, pyv8.JSObject):
        return value._host_value()
    return value


def _extent(value, default_depth=1):
    """Width, height and depth of a WebGPU extent or size."""
    raw = _unwrap(value)
    if isinstance(raw, (list, tuple)):
        dims = list(raw)
    elif isinstance(raw, pyv8.JSObject) or isinstance(value, pyv8.JSObject):
        try:
            dims = list(sequence(value))
        except (IdlArgumentError, TypeError):
            dims = None
        if dims is None:
            settings = _dict(value)
            return (int(number(settings.get("width", 1))),
                    int(number(settings.get("height", 1))),
                    int(number(settings.get("depthOrArrayLayers", default_depth))))
    elif isinstance(raw, dict):
        return (int(number(raw.get("width", 1))),
                int(number(raw.get("height", 1))),
                int(number(raw.get("depthOrArrayLayers", default_depth))))
    else:
        dims = [raw]
    values = [int(number(item)) for item in dims if not is_nullish(item)]
    width = values[0] if len(values) > 0 else 1
    height = values[1] if len(values) > 1 else 1
    depth = values[2] if len(values) > 2 else default_depth
    return width, height, depth


_VEC2_RE = re.compile(r"vec2f\s*\(\s*([-+0-9.eE]+)\s*,\s*([-+0-9.eE]+)\s*\)")
_FRAGMENT_RETURN_RE = re.compile(r"@fragment\b.*?return\s+vec4f\s*\((.*?)\)\s*;", re.S)
_BINARY_OPS = {ast.Add: operator.add, ast.Sub: operator.sub,
               ast.Mult: operator.mul, ast.Div: operator.truediv}
_UNARY_OPS = {ast.UAdd: operator.pos, ast.USub: operator.neg}
_WGSL_FUNCS = {"sin": math.sin, "cos": math.cos, "tan": math.tan, "abs": abs,
               "sqrt": math.sqrt, "floor": math.floor, "ceil": math.ceil}


def _eval_wgsl_expression(text):
    """Evaluate a constant WGSL float expression with the allowed math functions."""
    def walk(node):
        if isinstance(node, ast.Expression):
            return walk(node.body)
        if isinstance(node, ast.Constant) and isinstance(node.value, (int, float)):
            return float(node.value)
        if isinstance(node, ast.UnaryOp) and type(node.op) in _UNARY_OPS:
            return _UNARY_OPS[type(node.op)](walk(node.operand))
        if isinstance(node, ast.BinOp) and type(node.op) in _BINARY_OPS:
            return _BINARY_OPS[type(node.op)](walk(node.left), walk(node.right))
        if (isinstance(node, ast.Call) and isinstance(node.func, ast.Name)
                and node.func.id in _WGSL_FUNCS and len(node.args) == 1
                and not node.keywords):
            return _WGSL_FUNCS[node.func.id](walk(node.args[0]))
        raise ValueError("unsupported WGSL expression")
    try:
        return walk(ast.parse(text, mode="eval"))
    except (SyntaxError, ValueError, TypeError, ZeroDivisionError):
        return None


def _shader_positions(code):
    """The three vertex positions of the reference probe's full-screen triangle."""
    points = [(float(x), float(y)) for x, y in _VEC2_RE.findall(code)]
    return tuple(points[:3]) if len(points) >= 3 else None


def _shader_color(code):
    """The fragment shader's constant RGBA color, quantized as a unorm8 target."""
    match = _FRAGMENT_RETURN_RE.search(code)
    if match is None:
        return None
    components = []
    depth = 0
    start = 0
    expression = match.group(1)
    parts = []
    for index, char in enumerate(expression):
        if char == '(':
            depth += 1
        elif char == ')':
            depth -= 1
        elif char == ',' and depth == 0:
            parts.append(expression[start:index])
            start = index + 1
    parts.append(expression[start:])
    if len(parts) != 4:
        return None
    for part in parts:
        value = _eval_wgsl_expression(part.strip())
        if value is None:
            return None
        components.append(max(0, min(255, int(round(value * 255.0)))))
    return tuple(components)


def _array_buffer(data, services):
    """Bytes as an ``ArrayBuffer`` in the realm that called ``getMappedRange``."""
    if pyv8.current_context() is not None:
        return pyv8.JSTypeArray(list(data), pyv8.ArrayType.Uint8Array)._get("buffer")
    context = getattr(services, "v8_context", None)
    realm = getattr(services, "realm_services", None)
    if context is None and realm is not None:
        context = getattr(realm, "v8_context", None)
    if context is None:
        raise RuntimeError("GPUBuffer has no realm in which to build an ArrayBuffer")
    return context.to_js(bytes(data))


@interface('GPUTexture', None)
class GPUTexture:
    def __init__(self, *, width=1, height=1, depth=1, format="rgba8unorm",
                 usage=0, label="", services=None, **_):
        self._width = int(width)
        self._height = int(height)
        self._depth = int(depth)
        self._format = str(format)
        self._usage = int(usage)
        self._label = str(label)
        self._services = services
        self._pixels = bytearray(self._width * self._height * 4)

    def get_width(self): return self._width
    def get_height(self): return self._height
    def get_depthOrArrayLayers(self): return self._depth
    def get_mipLevelCount(self): return 1
    def get_sampleCount(self): return 1
    def get_dimension(self): return "2d"
    def get_format(self): return self._format
    def get_usage(self): return self._usage
    def get_textureBindingViewDimension(self): return "2d"
    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))

    def fn_createView(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        label = dom_string(settings.get("label", "")) if "label" in settings else ""
        return GPUTextureView(texture=self, label=label)

    def fn_destroy(self, *_extra):
        return None


@interface('GPUTextureView', None)
class GPUTextureView:
    def __init__(self, *, texture=None, label="", **_):
        self._texture = texture
        self._label = str(label)

    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))


@interface('GPUBuffer', None)
class GPUBuffer:
    def __init__(self, *, size=0, usage=0, label="", services=None, **_):
        self._size = int(size)
        self._usage = int(usage)
        self._label = str(label)
        self._services = services
        self._data = bytearray(self._size)
        self._map_state = "unmapped"
        self._mapped = False

    def get_size(self): return self._size
    def get_usage(self): return self._usage
    def get_mapState(self): return self._map_state
    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))

    def fn_mapAsync(self, mode=MISSING, offset=0, size=None, *_extra):
        self._mapped = True
        self._map_state = "mapped"
        return settled(self._services, value=pyv8.Undefined)

    def fn_getMappedRange(self, offset=0, size=None, *_extra):
        start = 0 if is_nullish(offset) else int(number(offset))
        if is_nullish(size):
            end = self._size
        else:
            end = start + int(number(size))
        return _array_buffer(self._data[start:end], self._services)

    def fn_unmap(self, *_extra):
        self._mapped = False
        self._map_state = "unmapped"
        return None

    def fn_destroy(self, *_extra):
        self._mapped = False
        self._map_state = "unmapped"
        return None


@interface('GPUShaderModule', None)
class GPUShaderModule:
    def __init__(self, *, code="", label="", **_):
        self._code = str(code)
        self._label = str(label)

    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))

    def fn_getCompilationInfo(self, *_extra):
        return {"messages": []}


@interface('GPURenderPipeline', None)
class GPURenderPipeline:
    def __init__(self, *, vertices=None, color=None, label="", **_):
        self._vertices = vertices
        self._color = color
        self._label = str(label)

    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))


@interface('GPURenderPassEncoder', None)
class GPURenderPassEncoder:
    def __init__(self, *, owner=None, texture=None, clear=(0, 0, 0, 0), label="", **_):
        self._owner = owner
        self._texture = texture
        self._clear = clear
        self._pipeline = None
        self._draw_count = 0
        self._ended = False
        self._label = str(label)

    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))

    def fn_setPipeline(self, pipeline=MISSING, *_extra):
        self._pipeline = _unwrap(pipeline)
        return None

    def fn_draw(self, vertex_count=0, *_extra):
        self._draw_count += int(number(vertex_count)) if not is_nullish(vertex_count) else 0
        return None

    def fn_end(self, *_extra):
        if not self._ended:
            self._ended = True
            if self._owner is not None:
                self._owner._commands.append(("render", self))
        return None


@interface('GPUCommandEncoder', None)
class GPUCommandEncoder:
    def __init__(self, *, label="", **_):
        self._label = str(label)
        self._commands = []

    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))

    def fn_beginRenderPass(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        attachments = settings.get("colorAttachments")
        items = sequence(attachments) if not is_nullish(attachments) else []
        first = _dict(items[0]) if items else {}
        view = _unwrap(first.get("view"))
        texture = getattr(view, "_texture", None)
        raw_clear = first.get("clearValue")
        if is_nullish(raw_clear):
            clear = (0.0, 0.0, 0.0, 0.0)
        else:
            clear = tuple(float(number(item)) for item in sequence(raw_clear))
            if len(clear) < 4:
                clear = clear + (0.0,) * (4 - len(clear))
        label = dom_string(settings.get("label", "")) if "label" in settings else ""
        return GPURenderPassEncoder(owner=self, texture=texture, clear=clear, label=label)

    def fn_copyTextureToBuffer(self, source=MISSING, destination=MISSING,
                               copy_size=MISSING, *_extra):
        source_settings = _dict(source)
        destination_settings = _dict(destination)
        texture = _unwrap(source_settings.get("texture"))
        buffer = _unwrap(destination_settings.get("buffer"))
        bytes_per_row = int(number(destination_settings.get("bytesPerRow", 0)) or 0)
        width, height, depth = _extent(copy_size) if copy_size is not MISSING else (1, 1, 1)
        self._commands.append(("copy", texture, buffer, bytes_per_row,
                               width, height, depth))
        return None

    def fn_finish(self, descriptor=MISSING, *_extra):
        settings = _dict(descriptor)
        label = dom_string(settings.get("label", "")) if "label" in settings else ""
        return GPUCommandBuffer(commands=self._commands, label=label)


@interface('GPUCommandBuffer', None)
class GPUCommandBuffer:
    def __init__(self, *, commands=(), label="", **_):
        self._commands = list(commands)
        self._label = str(label)

    def get_label(self): return self._label
    def set_label(self, value): self._label = str(dom_string(value))

    def _execute(self):
        for command in self._commands:
            if command[0] == "render":
                _execute_render(command[1])
            elif command[0] == "copy":
                _execute_copy(*command[1:])


def _clear_texture(texture, clear):
    if texture is None:
        return
    rgba = tuple(max(0, min(255, int(round(value * 255.0)))) for value in clear[:4])
    width, height = texture._width, texture._height
    texture._pixels = bytearray(bytes(rgba) * (width * height))


def _execute_render(pass_encoder):
    texture = pass_encoder._texture
    if texture is None:
        return
    _clear_texture(texture, pass_encoder._clear)
    pipeline = pass_encoder._pipeline
    if not pass_encoder._draw_count or pipeline is None:
        return
    positions = pipeline._vertices
    color = pipeline._color
    if not positions or len(positions) != 3 or color is None:
        return
    width, height = texture._width, texture._height
    points = [((x + 1.0) * width * 0.5, (1.0 - y) * height * 0.5)
              for x, y in positions]

    def edge(a, b, px, py):
        return (px - a[0]) * (b[1] - a[1]) - (py - a[1]) * (b[0] - a[0])

    pixel = bytes(color)
    for py in range(height):
        cy = py + 0.5
        for px in range(width):
            cx = px + 0.5
            e0 = edge(points[0], points[1], cx, cy)
            e1 = edge(points[1], points[2], cx, cy)
            e2 = edge(points[2], points[0], cx, cy)
            if (e0 >= -1e-9 and e1 >= -1e-9 and e2 >= -1e-9) or (
                    e0 <= 1e-9 and e1 <= 1e-9 and e2 <= 1e-9):
                offset = (py * width + px) * 4
                texture._pixels[offset:offset + 4] = pixel


def _execute_copy(texture, buffer, bytes_per_row, width, height, depth):
    if texture is None or buffer is None:
        return
    row_bytes = bytes_per_row if bytes_per_row > 0 else width * 4
    source_w = texture._width
    for row in range(min(height, texture._height)):
        source_start = row * source_w * 4
        take = min(width * 4, row_bytes, source_w * 4)
        start = row * row_bytes
        if start >= len(buffer._data):
            break
        take = min(take, len(buffer._data) - start)
        if take > 0:
            buffer._data[start:start + take] = texture._pixels[source_start:source_start + take]


@interface('GPUAdapter', None)
class GPUAdapter:
    """The adapter a profile reports, with the features, limits and info it answers."""

    def __init__(self, *, features=(), limits=None, info=None, services=None, **_):
        self._feature_names = tuple(features)
        self._features = GPUSupportedFeatures(self._feature_names)
        self._limits = GPUSupportedLimits(limits)
        self._info_source = dict(info or {})
        self._info = GPUAdapterInfo(self._info_source)
        self._services = services
        self._consumed = False

    def get_features(self): return self._features
    def get_limits(self): return self._limits
    def get_info(self): return self._info

    def fn_requestDevice(self, descriptor=MISSING, *_extra):
        invalid = promise_receiver_error(self, GPUAdapter, 'requestDevice')
        if invalid is not None:
            return invalid
        if self._consumed:
            return settled(self._services, error=dom_exception(
                'OperationError',
                "Failed to execute 'requestDevice' on 'GPUAdapter': adapter is "
                '"consumed": it has already been used to create a device'))
        options = {} if descriptor is MISSING or is_nullish(descriptor) else dictionary(descriptor)
        raw_features = options.get("requiredFeatures")
        requested = ([] if raw_features is None
                     else [str(dom_string(item)) for item in sequence(raw_features)])
        unsupported = [name for name in requested if name not in self._feature_names]
        if unsupported:
            return settled(self._services, error=dom_exception(
                'OperationError',
                "Failed to execute 'requestDevice' on 'GPUAdapter': Unsupported feature: "
                + unsupported[0]))
        raw_limits = options.get("requiredLimits")
        limits = dict(_GPU_DEVICE_LIMITS)
        if raw_limits is not None:
            wanted = dictionary(raw_limits)
            for name, value in wanted.items():
                if name in limits and value is not None:
                    limits[name] = max(limits[name], int(number(value)))
        self._consumed = True
        device_features = ["core-features-and-limits"]
        device_features.extend(name for name in requested
                               if name not in device_features)
        device = GPUDevice(features=device_features, limits=limits,
                           adapter_info=self._info_source, services=self._services)
        return settled(self._services, value=device)


@interface('GPU', None)
class GPU:
    """The entry point to WebGPU, as a browser without a backend reports it."""

    def __init__(self, services=None, **_):
        self._services = services
        self._features = None

    def get_wgslLanguageFeatures(self):
        if self._features is None:
            environment = environment_of(self._services)
            gpu = getattr(environment, "gpu", None) if environment is not None else None
            names = gpu.wgsl_features if gpu is not None and gpu.wgsl_features else None
            self._features = WGSLLanguageFeatures(names=names or _WGSL_LANGUAGE_FEATURES)
        return self._features

    def fn_getPreferredCanvasFormat(self, *_extra):
        """The spec's default, and what Chrome reports on this platform."""
        return "bgra8unorm"

    def fn_requestAdapter(self, options=MISSING, *_extra):
        """The adapter the reference machine reports, shaped as the API describes one."""
        invalid = promise_receiver_error(self, GPU, 'requestAdapter')
        if invalid is not None:
            return invalid
        realm = getattr(self._services, "realm_services", None)
        if realm is None:
            return pyv8.Null
        if not getattr(self._services, 'gpu_enabled', True):
            return realm.promise_resolve(pyv8.Null)
        if not (options is MISSING or is_nullish(options)):
            settings = dictionary(options)
            if boolean(settings.get("forceFallbackAdapter")):
                return realm.promise_resolve(pyv8.Null)
        environment = environment_of(self._services)
        gpu = getattr(environment, "gpu", None) if environment is not None else None
        adapter_data = getattr(gpu, "adapter", None) or {}
        features = adapter_data.get("features") or _GPU_ADAPTER_FEATURES
        limits = adapter_data.get("limits") or _GPU_ADAPTER_LIMITS
        info = adapter_data.get("info") or _GPU_ADAPTER_INFO
        adapter = GPUAdapter(features=features, limits=limits, info=info,
                             services=self._services)
        return realm.promise_resolve(adapter)


__all__ = [
    "GPU", "GPUAdapter", "GPUAdapterInfo", "GPUDevice", "GPUQueue",
    "GPUSupportedFeatures", "GPUSupportedLimits", "WGSLLanguageFeatures",
    "GPUTexture", "GPUTextureView", "GPUBuffer", "GPUShaderModule",
    "GPURenderPipeline", "GPUCommandEncoder", "GPURenderPassEncoder",
    "GPUCommandBuffer",
]

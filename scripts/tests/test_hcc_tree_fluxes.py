"""Constitutive flux checks in x-fastest arrays."""

import numpy as np
from hcc_tree_fluxes import component, mean_component


def test_uniform_concentration_linear_pressure():
    p = np.array([[[3.0, 2.0, 1.0]]])
    c = np.full_like(p, 4)
    theta = np.ones_like(p)
    # Darcy speed k/mu * delta-p / h = 3. Closed ends halve the centre flux.
    params = {"h": 2, "k": 12, "mu": 2, "phi": 0.2, "diffusion": 100}
    np.testing.assert_equal(component(theta, p, c, 2, **params), [[[6, 12, 6]]])
    np.testing.assert_equal(component(theta, p, c, 1, **params), np.zeros_like(p))
    # Reverse flow uses the concentration on the high-index side.
    params["diffusion"] = 0
    np.testing.assert_equal(component(theta, -p, p, 2, **params), [[[-3, -4.5, -1.5]]])


def test_diffusive_gradient_partial_tissue_and_closed_lumen():
    c = np.array([0.0, 3.0, 6.0, np.nan, 7.0]).reshape(5, 1, 1)
    theta = np.array([1.0, 0.5, 1.0, 0.0, 1.0]).reshape(c.shape)
    # Harmonic share 2/3 gives -D phi (2/3) delta-C / h = -5.
    values = component(
        theta, np.ones_like(c), c, 0, h=2, k=1, mu=1, phi=0.25, diffusion=20
    )
    np.testing.assert_allclose(values.ravel(), [-2.5, -5, -2.5, np.nan, 0])
    np.testing.assert_allclose(mean_component(values, 2).ravel(), [-3.75, -2.5, 0])
